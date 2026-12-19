//! BD-046. These use the public classifier and maps; C-01 and the T-11
//! certificate profiles have additional independent test targets.
use frob_core::exact::{Budget, Int, Rational as Q};
use frob_lie::subgroups::{
    ClassifyError, ClosureWitness, Coordinate, HerveClass, JointMap, JointSubgroup, JointVerdict,
    MapError, NormalForm, Screw, ScrewBasis, bracket, classify,
};

#[path = "subgroups/classes.rs"]
mod classes;
#[path = "subgroups/map_laws.rs"]
mod map_laws;
#[path = "subgroups/oracle.rs"]
mod oracle;

fn q(n: i64, d: i64) -> Q {
    Q::new(Int::from(n), Int::from(d), &mut Budget::default()).unwrap()
}

fn axis(index: usize) -> Screw {
    std::array::from_fn(|i| Q::from(i64::from(i == index)))
}

fn verdict(rows: Vec<Screw>) -> JointVerdict {
    classify(&ScrewBasis::new(rows)).unwrap()
}

fn subgroup(rows: Vec<Screw>) -> Box<JointSubgroup> {
    match verdict(rows) {
        JointVerdict::Subgroup(g) => g,
        other => panic!("expected a closed joint, got {other:?}"),
    }
}

fn fixtures() -> [(HerveClass, Vec<Screw>); 12] {
    use HerveClass::*;
    let pitch = q(1, 200);
    let mut helix = axis(2);
    helix[5] = pitch.clone();
    [
        (Identity, vec![]),
        (LineTranslation, vec![axis(3)]),
        (Rotation, vec![axis(2)]),
        (
            Helical {
                pitch: pitch.clone(),
            },
            vec![helix.clone()],
        ),
        (PlanarTranslation, vec![axis(3), axis(4)]),
        (Cylindrical, vec![axis(2), axis(5)]),
        (SpatialTranslation, vec![axis(3), axis(4), axis(5)]),
        (PlanarGliding, vec![axis(2), axis(3), axis(4)]),
        (Spherical, vec![axis(0), axis(1), axis(2)]),
        (TranslatingScrew { pitch }, vec![helix, axis(3), axis(4)]),
        (Schoenflies, vec![axis(2), axis(3), axis(4), axis(5)]),
        (Se3, (0..6).map(axis).collect()),
    ]
}

#[test]
fn herve_twelve_classes_canonical() {
    for (class, screws) in fixtures() {
        let g = subgroup(screws.clone());
        assert_eq!(g.class, class);
        assert_eq!(g.screws.screws(), screws);
        assert_eq!(g.reduced.screws(), screws);
        assert!(matches!(g.witness, ClosureWitness::Closed { .. }));
    }
}

#[test]
fn spherical_centre_recovered() {
    let mut screws = vec![axis(0), axis(1), axis(2)];
    // The rows of the linear block are c × ex, c × ey, c × ez.
    screws[0][4] = q(5, 7);
    screws[0][5] = 2.into();
    screws[1][3] = q(-5, 7);
    screws[1][5] = q(1, 3);
    screws[2][3] = (-2).into();
    screws[2][4] = q(-1, 3);
    let g = subgroup(screws);
    assert_eq!(g.class, HerveClass::Spherical);
    assert_eq!(
        g.normal_form,
        NormalForm::Centre([q(1, 3), (-2).into(), q(5, 7)])
    );
}

#[test]
fn universal_joint_is_product() {
    let v = verdict(vec![axis(0), axis(1)]);
    let JointVerdict::Product {
        factors,
        generated,
        extension,
        ..
    } = &v
    else {
        panic!("universal joint falsely closed")
    };
    assert_eq!(*factors, [HerveClass::Rotation, HerveClass::Rotation]);
    assert_eq!(*generated, HerveClass::Spherical);
    assert_eq!(*extension, [[0, 1]]);
    assert_eq!(v.joint_map().unwrap().generators().len(), 2);
    assert_eq!(v.generated_subgroup().screws.screws().len(), 3);
}

#[test]
fn rotation_plus_perpendicular_translation_not_closed() {
    for (a, b) in [(0, 4), (2, 3)] {
        let v = verdict(vec![axis(a), axis(b)]);
        let reverse = verdict(vec![axis(b), axis(a)]);
        let JointVerdict::Product {
            factors, generated, ..
        } = &v
        else {
            panic!("KA-039")
        };
        let JointVerdict::Product { factors: other, .. } = &reverse else {
            panic!("reversed KA-039")
        };
        assert_eq!(
            *factors,
            [HerveClass::Rotation, HerveClass::LineTranslation]
        );
        assert_eq!(*other, [HerveClass::LineTranslation, HerveClass::Rotation]);
        assert_eq!(*generated, HerveClass::PlanarGliding);
        assert_eq!(
            v.generated_subgroup().frame_digest,
            reverse.generated_subgroup().frame_digest
        );
    }
}

#[test]
fn tiny_pitch_exact() {
    let mut s = axis(2);
    let p = q(1, 1_000_000_000);
    s[5] = p.clone();
    let g = subgroup(vec![s]);
    assert_eq!(g.class, HerveClass::Helical { pitch: p });
    let rounded = g.class.pitch().unwrap();
    let n = rounded.numerator().magnitude_u64().unwrap();
    let d = rounded.denominator().magnitude_u64().unwrap();
    let tolerant = if (n as f64 / d as f64) < 1e-6 {
        HerveClass::Rotation
    } else {
        g.class.clone()
    };
    assert_ne!(tolerant, g.class);
}

#[test]
fn witness_closed_structure_constants() {
    let g = subgroup((0..3).map(axis).collect());
    let ClosureWitness::Closed {
        structure_constants: c,
    } = g.witness
    else {
        panic!("open sphere")
    };
    let mut expected = vec![vec![vec![Q::from(0); 3]; 3]; 3];
    for (i, j, k) in [(0, 1, 2), (1, 2, 0), (2, 0, 1)] {
        expected[i][j][k] = 1.into();
        expected[j][i][k] = (-1).into();
    }
    assert_eq!(c, expected);
}

#[test]
fn witness_not_closed_covector() {
    let v = verdict(vec![axis(0), axis(1)]);
    let JointVerdict::Product {
        witness:
            ClosureWitness::NotClosed {
                covector,
                pair,
                value,
            },
        ..
    } = v
    else {
        panic!("missing separation")
    };
    assert_eq!(*covector, axis(2));
    assert_eq!(pair, (0, 1));
    assert_eq!(value, Q::from(1));
}

#[test]
fn degenerate_basis_reported() {
    let mut h = axis(2);
    h[5] = 1.into();
    for (rows, rank, dependent) in [
        (vec![axis(2), axis(5), h], 2, vec![2]),
        (vec![axis(2), axis(2), axis(5)], 2, vec![1]),
        ((0..6).chain(0..2).map(axis).collect(), 6, vec![6, 7]),
        (vec![[0; 6].map(Q::from)], 0, vec![0]),
    ] {
        assert_eq!(
            classify(&ScrewBasis::new(rows)),
            Err(ClassifyError::Degenerate { rank, dependent })
        );
    }
}

#[test]
fn tilted_planar_gliding_not_closed() {
    let mut tilted = axis(4);
    tilted[5] = q(1, 1000);
    let v = verdict(vec![axis(2), axis(3), tilted]);
    assert_eq!(v.generated_subgroup().class, HerveClass::Schoenflies);
    let JointVerdict::Product {
        witness:
            ClosureWitness::NotClosed {
                covector,
                pair,
                value,
            },
        ..
    } = v
    else {
        panic!("tilted plane treated as closed")
    };
    assert_eq!(pair, (0, 1));
    let mut expected = [0; 6].map(Q::from);
    expected[4] = q(1, 1_000_001);
    expected[5] = q(-1000, 1_000_001);
    assert_eq!(*covector, expected);
    assert_eq!(value, q(1, 1_000_001));
}

#[test]
fn oversize_rational_refused_215() {
    let mut row = axis(3);
    let mut wider = Budget::new("test", "2^4096", 4097);
    row[3] = Q::new(Int::one().times_pow2(4096), Int::one(), &mut wider).unwrap();
    let Err(ClassifyError::Budget(e)) = classify(&ScrewBasis::new(vec![row])) else {
        panic!("oversize accepted")
    };
    assert_eq!((e.budget_bits, e.cap_bits), (4097, 4096));
    assert!(e.expression.contains("bracket"));
    assert!(e.ranges.contains("screws"));
    assert_eq!(
        e.refusal().code,
        frob_core::refusal::RefusalCode::FrobRef215
    );
}
