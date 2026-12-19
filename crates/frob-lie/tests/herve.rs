//! T-11. Read the offered screw bases directly, without using the producer.
//! As a cross-check use commutators of homogeneous 4×4 generators instead
//! of expanding the six-vector cross-product formula used by the auditor.

use frob_core::{
    exact::{Budget, Rational as Q, linalg::rank},
    json::{Json, Limits, admit},
};
use std::{fs, path::Path};

type Screw = [Q; 6];
type Matrix = [[Q; 4]; 4];

fn at<'a, 'b>(v: &'a Json<'b>, k: &str) -> &'a Json<'b> {
    &v.get(k).unwrap().value
}

fn coords(row: &Json<'_>) -> Vec<Q> {
    row.as_array()
        .unwrap()
        .iter()
        .map(|x| x.value.as_str().unwrap().parse().unwrap())
        .collect()
}

fn payload<T>(name: &str, read: impl FnOnce(&Json<'_>) -> T) -> T {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../frob-cert/tests/specimens/poly-identity")
            .join(format!("{name}.frobcert")),
    )
    .unwrap();
    let doc = admit(&bytes, &Limits::default()).unwrap();
    read(at(at(doc.value(), "proof"), "payload"))
}

fn screws(v: &Json<'_>) -> Vec<Screw> {
    at(v, "screws")
        .as_array()
        .unwrap()
        .iter()
        .map(|row| coords(&row.value).try_into().unwrap())
        .collect()
}

fn e(i: usize) -> Screw {
    std::array::from_fn(|j| Q::from(i64::from(i == j)))
}

fn matrix(s: &Screw) -> Matrix {
    let [a, b, c, x, y, z] = s.clone();
    let neg = |q: &Q| Q::from(0).minus(q, &mut Budget::default()).unwrap();
    [
        [0.into(), neg(&c), b.clone(), x],
        [c, 0.into(), neg(&a), y],
        [neg(&b), a, 0.into(), z],
        [0; 4].map(Q::from),
    ]
}

fn dot<'a>(pairs: impl Iterator<Item = (&'a Q, &'a Q)>) -> Q {
    let mut budget = Budget::default();
    pairs.fold(Q::from(0), |sum, (x, y)| {
        let term = x.times(y, &mut budget).unwrap();
        sum.plus(&term, &mut budget).unwrap()
    })
}

fn commutator(left: &Screw, right: &Screw) -> Screw {
    let a = matrix(left);
    let b = matrix(right);
    let entry = |i: usize, j: usize| {
        let ab = dot((0..4).map(|k| (&a[i][k], &b[k][j])));
        let ba = dot((0..4).map(|k| (&b[i][k], &a[k][j])));
        ab.minus(&ba, &mut Budget::default()).unwrap()
    };
    [
        entry(2, 1),
        entry(0, 2),
        entry(1, 0),
        entry(0, 3),
        entry(1, 3),
        entry(2, 3),
    ]
}

fn verify_constants(p: &Json<'_>) -> bool {
    let b = screws(p);
    let mut constants = at(p, "constants").as_array().unwrap().iter();
    for (i, left) in b.iter().enumerate() {
        for right in &b[i + 1..] {
            let Some(row) = constants.next() else {
                return false;
            };
            let c = coords(&row.value);
            if c.len() != b.len() {
                return false;
            }
            let sum: Screw = std::array::from_fn(|k| dot(c.iter().zip(b.iter().map(|v| &v[k]))));
            if commutator(left, right) != sum {
                return false;
            }
        }
    }
    constants.next().is_none()
}

#[test]
fn twelve_classes_table() {
    for (name, d, r) in [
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
        payload(&format!("accept-T-11-{name}"), |p| {
            let b = screws(p);
            let dim = |n: usize| {
                let rows = b.iter().map(|s| s[..n].to_vec()).collect::<Vec<_>>();
                rank(&mut Budget::default(), &rows).unwrap()
            };
            assert_eq!((b.len(), dim(6), dim(3)), (d, d, r), "{name}");
            assert_eq!(at(p, "class").as_str(), Some(name));
            assert!(verify_constants(p), "{name}");
        });
    }
}

#[test]
fn spherical_closed() {
    payload("accept-T-11-spherical", |p| {
        let b = screws(p);
        assert_eq!(b, [e(0), e(1), e(2)]);
        for i in 0..3 {
            assert_eq!(commutator(&b[i], &b[(i + 1) % 3]), b[(i + 2) % 3]);
        }
    });
}

#[test]
fn cylindrical_closed() {
    payload("accept-T-11-cylindrical", |p| {
        let b = screws(p);
        assert_eq!(b, [e(2), e(5)]);
        assert_eq!(commutator(&b[0], &b[1]), [0; 6].map(Q::from));
    });
}

fn product(name: &str, class: &str, axis: usize) {
    payload(name, |p| {
        let b = screws(p);
        let covector = coords(at(at(p, "nonclosure"), "covector"));
        assert_eq!(covector, e(axis));
        for s in &b {
            assert!(dot(s.iter().zip(&covector)).is_zero());
        }
        let y = commutator(&b[0], &b[1]);
        assert_eq!(y, e(axis));
        assert_eq!(dot(y.iter().zip(&covector)), Q::from(1));
        assert_eq!(at(p, "generated").as_str(), Some(class));
        let rows = [b[0].to_vec(), b[1].to_vec(), y.to_vec()];
        assert_eq!(rank(&mut Budget::default(), &rows).unwrap(), 3);
    });
}

#[test]
fn universal_not_closed() {
    product("accept-T-11-universal", "spherical", 2);
}

#[test]
fn parallel_revolutes_generate_planar_gliding() {
    product("accept-T-11-parallel", "planar-gliding", 3);
}

#[test]
fn helical_pitch_recovered() {
    for expected in [true, false] {
        payload(
            if expected {
                "accept-T-11-helical"
            } else {
                "reject-T-11-pitch"
            },
            |p| {
                let b = screws(p);
                let (w, v) = b[0].split_at(3);
                let a = dot(w.iter().zip(v));
                let den = dot(w.iter().zip(w));
                let pitch = a.divide(&den, &mut Budget::default()).unwrap();
                assert_eq!(pitch.to_string(), "1/1000000000");
                assert_eq!(
                    at(p, "pitch").as_str() == Some(pitch.to_string().as_str()),
                    expected
                );
            },
        );
    }
}

#[test]
fn structure_constant_mutant_rejects() {
    assert!(!payload("reject-T-11-coefficient", verify_constants));
}

#[test]
fn universal_with_structure_constants_rejects() {
    assert!(!payload("reject-T-11-universal", verify_constants));
}

#[test]
fn spherical_non_closure_claim_rejects() {
    payload("reject-T-11-spherical", |p| {
        let b = screws(p);
        let covector = coords(at(at(p, "nonclosure"), "covector"));
        assert_eq!(dot(b[2].iter().zip(&covector)), Q::from(1));
        assert_eq!(commutator(&b[0], &b[1]), b[2]);
    });
}
