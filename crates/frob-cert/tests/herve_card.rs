//! The T-11 replay boundary only has certificate bytes and its own arithmetic.
use frob_cert::{
    Verdict, audit_bytes_with_query, blake3,
    json::{JsonValue as Json, parse_canonical, serialize_canonical},
    limits::COMPILED_LIMITS,
    schema::bundle_leaf_digest,
};
use std::{fs, io::Write, path::PathBuf, process::Command};

fn path(stem: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/specimens/poly-identity")
        .join(format!("{stem}.frobcert"))
}

fn query(doc: &Json) -> &[u8] {
    doc.get("query")
        .unwrap()
        .get("bytes")
        .unwrap()
        .as_str()
        .unwrap()
        .as_bytes()
}

fn check(stem: &str, expected: Result<(&str, &str, i64, i64, i64), &str>) {
    let bytes = fs::read(path(stem)).unwrap();
    let doc = parse_canonical(&bytes, &COMPILED_LIMITS).unwrap();
    let leaf = blake3::to_hex(&bundle_leaf_digest(&doc).unwrap());
    assert_eq!(
        doc.get("lineage")
            .unwrap()
            .get("merkle_root")
            .unwrap()
            .as_str(),
        Some(leaf.as_str())
    );
    let audit = audit_bytes_with_query(&bytes, Some(query(&doc)), COMPILED_LIMITS, false);
    let output = Command::new(env!("CARGO_BIN_EXE_frob-verify"))
        .arg("--json")
        .arg(path(stem))
        .output()
        .unwrap();
    let exit = if expected.is_ok() { 0 } else { 3 };
    assert_eq!(
        output.status.code(),
        Some(exit),
        "{stem} {audit:?} {output:?}"
    );
    let report = parse_canonical(
        output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout),
        &COMPILED_LIMITS,
    )
    .unwrap();
    let [row] = report.get("reports").unwrap().as_arr().unwrap() else {
        panic!("expected exactly one report for {stem}");
    };
    match expected {
        Ok((class, generated, d, r, n)) => {
            assert_eq!(audit.verdict, Verdict::Accept, "{stem} {audit:?}");
            let values = audit.recomputed_values.unwrap();
            for (key, want) in [
                ("angular_rank", Json::Int(r)),
                ("class", Json::Str(class.into())),
                ("dimension", Json::Int(d)),
                ("generated", Json::Str(generated.into())),
                ("generated_dimension", Json::Int(n)),
                (
                    "pitch",
                    Json::Str(
                        if matches!(class, "helical" | "translating-screw") {
                            "1/1000000000"
                        } else {
                            "0"
                        }
                        .into(),
                    ),
                ),
            ] {
                assert_eq!(values.get(key), Some(&want), "{stem} {key}");
                assert_eq!(row.get("recomputed_values").unwrap().get(key), Some(&want));
            }
        }
        Err(problem) => {
            let Verdict::Reject {
                rule,
                message,
                refusal,
                ..
            } = audit.verdict
            else {
                panic!("{stem} accepted");
            };
            assert_eq!(rule, "poly-identity.check-failed", "{stem} {message}");
            assert_eq!(refusal, Some("FROB-REF-829"));
            assert!(message.contains(problem), "{stem} {message}");
            assert!(audit.recomputed_values.is_none());
            assert_eq!(row.get("rule").and_then(Json::as_str), Some(rule));
        }
    }
    writeln!(
        std::io::stdout().lock(),
        "herve_card stem={stem} leaf={leaf} bytes={} digest={} exit={exit}",
        bytes.len(),
        blake3::hash_hex(&bytes),
    )
    .unwrap();
}

#[test]
fn twelve_classes_table() {
    for (class, d, r) in [
        ("identity", 0, 0),
        ("line-translation", 1, 0),
        ("rotation", 1, 1),
        ("helical", 1, 1),
        ("planar-translation", 2, 0),
        ("cylindrical", 2, 1),
        ("spatial-translation", 3, 0),
        ("planar-gliding", 3, 1),
        ("spherical", 3, 3),
        ("translating-screw", 3, 1),
        ("schoenflies", 4, 1),
        ("se3", 6, 3),
    ] {
        check(&format!("accept-T-11-{class}"), Ok((class, class, d, r, d)));
    }
}

#[test]
fn products_prove_failure_of_closure_and_the_generated_class() {
    check(
        "accept-T-11-universal",
        Ok(("product", "spherical", 2, 3, 3)),
    );
    check(
        "accept-T-11-parallel",
        Ok(("product", "planar-gliding", 2, 1, 3)),
    );
}

#[test]
fn universal_with_structure_constants_rejects() {
    check(
        "reject-T-11-universal",
        Err("references 3 generators, expected 2"),
    );
}

#[test]
fn spherical_non_closure_claim_rejects() {
    check(
        "reject-T-11-spherical",
        Err("covector on screw 2 = 1, expected 0"),
    );
}

#[test]
fn structure_constant_mutant_rejects() {
    check(
        "reject-T-11-coefficient",
        Err("bracket[0,1][2] = 1, structure constants give -1"),
    );
}

#[test]
fn infinitesimal_pitch_is_not_rotation() {
    check(
        "reject-T-11-pitch",
        Err("contradicts the proposed rotation"),
    );
}

fn field<'a>(x: &'a mut Json, key: &str) -> &'a mut Json {
    let Json::Obj(items) = x else {
        panic!("expected object")
    };
    &mut items.iter_mut().find(|(k, _)| k == key).unwrap().1
}

fn forged(stem: &str, key: &str, x: Json, expected: &str) {
    let bytes = fs::read(path(stem)).unwrap();
    let mut doc = parse_canonical(&bytes, &COMPILED_LIMITS).unwrap();
    *field(field(field(&mut doc, "proof"), "payload"), key) = x;
    let digest = blake3::to_hex(&bundle_leaf_digest(&doc).unwrap());
    *field(field(&mut doc, "lineage"), "merkle_root") = Json::Str(digest);
    let audit = audit_bytes_with_query(
        serialize_canonical(&doc).as_bytes(),
        Some(query(&doc)),
        COMPILED_LIMITS,
        false,
    );
    let Verdict::Reject { rule, message, .. } = audit.verdict else {
        panic!("accepted forged {key}");
    };
    assert_eq!(rule, expected, "{key} {message}");
}

#[test]
fn arithmetic_and_query_are_both_bound() {
    let stem = "accept-T-11-universal";
    for key in ["class", "generated", "pitch", "screws"] {
        forged(
            stem,
            key,
            Json::Str("substitution".into()),
            "query.mismatch",
        );
    }
    let rule = "poly-identity.check-failed";
    forged(stem, "angular_rows", Json::Arr(vec![Json::Int(0); 3]), rule);
    forged(
        stem,
        "extension",
        Json::Arr(vec![Json::Arr(vec![Json::Int(1), Json::Int(2)])]),
        rule,
    );
    forged(stem, "constants", Json::Arr(vec![]), rule);
    for (name, key) in [
        ("rotation", "direction"),
        ("cylindrical", "point"),
        ("spherical", "point"),
        ("planar-translation", "direction"),
    ] {
        forged(
            &format!("accept-T-11-{name}"),
            key,
            Json::Arr(vec![Json::Str("1".into()); 3]),
            rule,
        );
    }
}
