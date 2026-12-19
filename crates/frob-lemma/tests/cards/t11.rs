//! Hand-derived constants for a generating set of the rigid-motion algebra.
//! A signed k denotes ± the kth basis vector (one-based), 0 the zero bracket.
//! The serialization itself always stores the full coefficient vectors.
use super::at;
use frob_core::{
    exact::Rational as Q,
    id::hash_blob,
    json::{Limits, admit},
};
use frob_lemma::bundle::herve::{HerveClaim, Separation};
use std::{fs, path::Path};

type Screw = [Q; 6];

fn e(axis: usize) -> Screw {
    std::array::from_fn(|i| Q::from(i64::from(i == axis)))
}

fn closed(name: &str, ids: &[usize], angular_rows: &[u8], signs: &[i8]) -> HerveClaim {
    let d = ids.len();
    assert_eq!(signs.len(), d * d.saturating_sub(1) / 2);
    let mut screws = ids.iter().map(|&i| e(i)).collect::<Vec<_>>();
    let mut pitch = Q::from(0);
    if matches!(name, "helical" | "translating-screw") {
        pitch = "1/1000000000".parse().unwrap();
        screws[0][5] = pitch.clone();
    }
    let direction = match (d, angular_rows.len()) {
        (1, 0) => [1, 0, 0],
        (2, 0) | (_, 1) => [0, 0, 1],
        _ => [0; 3],
    };
    let constants = signs
        .iter()
        .map(|&s| {
            let mut c = vec![Q::from(0); d];
            if s != 0 {
                c[usize::from(s.unsigned_abs()) - 1] = Q::from(i64::from(s.signum()));
            }
            c
        })
        .collect();
    HerveClaim {
        screws,
        class: name.into(),
        generated: name.into(),
        pitch,
        point: [0; 3].map(Q::from),
        direction: direction.map(Q::from),
        constants,
        angular_rows: angular_rows.into(),
        extension: Vec::new(),
        nonclosure: None,
    }
}

fn spherical() -> HerveClaim {
    closed("spherical", &[0, 1, 2], &[0, 1, 2], &[3, -2, 1])
}

fn product(mut group: HerveClaim, axis: usize) -> HerveClaim {
    group.class = "product".into();
    assert_eq!(group.screws.pop(), Some(e(axis)));
    group.extension = vec![[0, 1]];
    group.nonclosure = Some(Separation {
        pair: [0, 1],
        covector: e(axis),
        value: Q::from(1),
    });
    group
}

fn fixture(claim: HerveClaim, key: &str, accept: bool) {
    let write = || {
        if accept {
            claim.write()
        } else {
            claim.write_negative_control()
        }
        .unwrap()
    };
    let written = write();
    assert_eq!(write().bundle_bytes, written.bundle_bytes);
    let prefix = if accept { "accept" } else { "reject" };
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../frob-cert/tests/specimens/poly-identity")
        .join(format!("{prefix}-T-11-{key}.frobcert"));
    assert_eq!(fs::read(path).unwrap(), written.bundle_bytes, "{key}");
    assert_eq!(hash_blob(&written.bundle_bytes), written.bundle_digest);
    let doc = admit(&written.bundle_bytes, &Limits::default()).unwrap();
    let query = at(doc.value(), "query");
    assert_eq!(
        at(query, "bytes").as_str().unwrap().as_bytes(),
        written.query_bytes
    );
    assert_eq!(
        at(query, "blake3").as_str().unwrap(),
        written.query_digest.to_hex()
    );
    let stmt = admit(&written.query_bytes, &Limits::default()).unwrap();
    let payload = at(at(doc.value(), "proof"), "payload");
    for k in ["class", "generated", "pitch", "schema"] {
        assert_eq!(
            at(at(stmt.value(), "statement"), k).as_str(),
            at(payload, k).as_str()
        );
    }
    assert_eq!(
        at(payload, "screws").as_array().unwrap().len(),
        claim.screws.len()
    );
}

#[test]
fn twelve_classes_table() {
    let rows = [
        closed("identity", &[], &[], &[]),
        closed("line-translation", &[3], &[], &[]),
        closed("rotation", &[2], &[0], &[]),
        closed("helical", &[2], &[0], &[]),
        closed("planar-translation", &[3, 4], &[], &[0]),
        closed("cylindrical", &[2, 5], &[0], &[0]),
        closed("spatial-translation", &[3, 4, 5], &[], &[0; 3]),
        closed("planar-gliding", &[2, 3, 4], &[0], &[3, -2, 0]),
        spherical(),
        closed("translating-screw", &[2, 3, 4], &[0], &[3, -2, 0]),
        closed("schoenflies", &[2, 3, 4, 5], &[0], &[3, -2, 0, 0, 0, 0]),
        closed(
            "se3",
            &[0, 1, 2, 3, 4, 5],
            &[0, 1, 2],
            &[3, -2, 0, 6, -5, 1, -6, 0, 4, 5, -4, 0, 0, 0, 0],
        ),
    ];
    assert_eq!(rows.len(), 12);
    for claim in rows {
        let key = claim.class.clone();
        fixture(claim, &key, true);
    }
}

#[test]
fn universal_not_closed() {
    fixture(product(spherical(), 2), "universal", true);
}

#[test]
fn parallel_revolutes_generate_planar_gliding() {
    // For A=Rz and B=Rz−Ty, the appended bracket is Tx, and both
    // [A,Tx] and [B,Tx] equal Ty = A−B.
    let mut group = closed("planar-gliding", &[2, 2, 3], &[0], &[3, 1, 1]);
    group.screws[1][4] = Q::from(-1);
    group.constants[1][1] = Q::from(-1);
    group.constants[2][1] = Q::from(-1);
    fixture(product(group, 3), "parallel", true);
}

#[test]
fn universal_with_structure_constants_rejects() {
    let mut false_closure = spherical();
    false_closure.screws.truncate(2);
    false_closure.angular_rows.truncate(2);
    false_closure.constants.truncate(1);
    // c12^3 = 1 would require a generator absent from this joint.
    fixture(false_closure, "universal", false);
}

#[test]
fn spherical_non_closure_claim_rejects() {
    let mut bad = product(spherical(), 2);
    bad.screws.push(e(2));
    bad.extension.clear();
    fixture(bad, "spherical", false);
}

#[test]
fn structure_constant_mutant_rejects() {
    let mut bad = spherical();
    bad.constants[0][2] = Q::from(-1);
    fixture(bad, "coefficient", false);
}

#[test]
fn helical_pitch_recovered() {
    let mut bad = closed("helical", &[2], &[0], &[]);
    assert_eq!(bad.pitch.to_string(), "1/1000000000");
    bad.class = "rotation".into();
    bad.generated = bad.class.clone();
    bad.pitch = Q::from(0);
    fixture(bad, "pitch", false);
}
