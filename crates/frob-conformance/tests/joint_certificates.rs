//! The classifier supplies every witness field. The serializer and verifier
//! share neither arithmetic nor JSON readers. A match against a reference
//! file covers the entire query, proof, normal form and lineage.
use frob_cert::{Verdict, audit_bytes_with_query, limits::COMPILED_LIMITS};
use frob_core::{
    exact::Rational,
    json::{Limits, admit},
};
use frob_lemma::bundle::herve::{HerveClaim, Separation};
use frob_lie::subgroups::{ClosureWitness, JointVerdict, Screw, ScrewBasis, classify};
use std::{fs, io::Write, path::Path};

fn claim(input: Vec<Screw>) -> Result<HerveClaim, &'static str> {
    let v = classify(&ScrewBasis::new(input)).unwrap();
    let group = v.generated_subgroup();
    let ClosureWitness::Closed {
        structure_constants,
    } = &group.witness
    else {
        return Err("generated algebra must be closed");
    };
    let mut constants = Vec::new();
    for (i, rows) in structure_constants.iter().enumerate() {
        constants.extend(rows.iter().skip(i + 1).cloned());
    }
    let (class, extension, nonclosure) = match &v {
        JointVerdict::Subgroup(g) => (g.class.label(), Vec::new(), None),
        JointVerdict::Product {
            extension,
            witness:
                ClosureWitness::NotClosed {
                    pair: (i, j),
                    covector,
                    value,
                },
            ..
        } => (
            "product",
            extension.clone(),
            Some(Separation {
                pair: [*i as u8, *j as u8],
                covector: (**covector).clone(),
                value: value.clone(),
            }),
        ),
        _ => return Err("ordered product needs a separation witness"),
    };
    let (direction, point) = group.normal_form.parameters();
    Ok(HerveClaim {
        screws: v.declared().screws().to_vec(),
        class: class.into(),
        generated: group.class.label().into(),
        pitch: group.class.pitch().unwrap_or_else(|| Rational::from(0)),
        constants,
        angular_rows: group.angular_rows.clone(),
        nonclosure,
        extension,
        point,
        direction,
    })
}

fn reference(stem: &str) -> Vec<u8> {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../frob-cert/tests/specimens/poly-identity")
        .join(format!("{stem}.frobcert"));
    fs::read(file).unwrap()
}

// Only the input screws enter the classification. No supplied witness,
// class, direction or pitch field contributes to the generated proof.
fn generate(label: &str) -> HerveClaim {
    let bytes = reference(&format!("accept-T-11-{label}"));
    let document = admit(&bytes, &Limits::default()).unwrap();
    let rows = &document
        .value()
        .get("proof")
        .unwrap()
        .value
        .get("payload")
        .unwrap()
        .value
        .get("screws")
        .unwrap()
        .value;
    claim(
        rows.as_array()
            .unwrap()
            .iter()
            .map(|row| {
                let coordinates = row.value.as_array().unwrap();
                assert_eq!(coordinates.len(), 6);
                std::array::from_fn(|k| coordinates[k].value.as_str().unwrap().parse().unwrap())
            })
            .collect(),
    )
    .expect("production classification witness")
}

fn replay(claim: &HerveClaim, key: &str, accept: bool) {
    let result = if accept {
        claim.write()
    } else {
        claim.write_negative_control()
    }
    .unwrap();
    let verdict = if accept { "accept" } else { "reject" };
    let stem = format!("{verdict}-T-11-{key}");
    if key != "tilt" {
        assert_eq!(result.bundle_bytes, reference(&stem), "{stem}");
    }
    let audit = audit_bytes_with_query(
        &result.bundle_bytes,
        Some(&result.query_bytes),
        COMPILED_LIMITS,
        false,
    );
    if accept {
        assert_eq!(audit.verdict, Verdict::Accept, "{stem}");
        let fields = audit.recomputed_values.unwrap();
        assert_eq!(
            fields.get("class").unwrap().as_str(),
            Some(claim.class.as_str())
        );
        assert_eq!(
            fields.get("generated").unwrap().as_str(),
            Some(claim.generated.as_str())
        );
    } else {
        assert!(
            matches!(
                audit.verdict,
                Verdict::Reject {
                    rule: "poly-identity.check-failed",
                    refusal: Some("FROB-REF-829"),
                    ..
                }
            ),
            "{stem} {:?}",
            audit.verdict
        );
    }
    writeln!(std::io::stdout().lock(),
        "marrow_joint_certificate stem={stem} class={} generated={} leaf={} digest={} verdict={verdict}",
        claim.class,claim.generated,result.merkle_root.to_hex(),result.bundle_digest.to_hex(),
    ).expect("write joint witness");
}

#[test]
fn t11_certificate_roundtrip() {
    for label in [
        "identity",
        "line-translation",
        "rotation",
        "helical",
        "planar-translation",
        "cylindrical",
        "spatial-translation",
        "planar-gliding",
        "spherical",
        "translating-screw",
        "schoenflies",
        "se3",
        "universal",
        "parallel",
    ] {
        replay(&generate(label), label, true);
    }
}

#[test]
fn t11_four_corrupt_witnesses_are_mathematical_rejections() {
    let mut phantom = generate("spherical");
    phantom.screws.truncate(2);
    phantom.angular_rows.truncate(2);
    phantom.constants.truncate(1);
    replay(&phantom, "universal", false);

    let mut false_separation = generate("spherical");
    false_separation.class = "product".into();
    false_separation.nonclosure = generate("universal").nonclosure;
    replay(&false_separation, "spherical", false);

    let mut sign_flip = generate("spherical");
    sign_flip.constants[0][2] = Rational::from(-1);
    replay(&sign_flip, "coefficient", false);

    let mut bad_pitch = generate("helical");
    bad_pitch.pitch = Rational::from(0);
    bad_pitch.class = "rotation".into();
    bad_pitch.generated = "rotation".into();
    replay(&bad_pitch, "pitch", false);
}

#[test]
fn tilted_planar_gliding_not_closed() {
    let mut screws = generate("planar-gliding").screws;
    screws[2][5] = "1/1000".parse().unwrap();
    let proposed = claim(screws).expect("tilted joint witness");
    assert_eq!(proposed.class, "product");
    assert_eq!(proposed.generated, "schoenflies");
    replay(&proposed, "tilt", true);
}
