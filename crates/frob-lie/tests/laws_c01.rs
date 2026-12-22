//! SPEC-C-01. The same classifier laws bind BD-046 via Classifier.
#![forbid(unsafe_code)]
#[path = "support/c01.rs"]
mod c01;
#[path = "support/c01_composition.rs"]
mod composition;
#[path = "support/live_c01.rs"]
mod live_c01;
use c01::*;
use std::io::Write as _;

fn plant() -> Defect {
    if frob_core::planted!(frob_lie::planted::CATALOG, "cx-019") {
        Defect::Count
    } else if frob_core::planted!(frob_lie::planted::CATALOG, "nc-0464") {
        Defect::DropLinear
    } else if frob_core::planted!(frob_lie::planted::CATALOG, "nc-0465") {
        Defect::SwapLinear
    } else if frob_core::planted!(frob_lie::planted::CATALOG, "nc-0466") {
        Defect::IgnorePitch
    } else if frob_core::planted!(frob_lie::planted::CATALOG, "nc-0467") {
        Defect::ForceLattice
    } else if frob_core::planted!(frob_lie::planted::CATALOG, "nc-0468") {
        Defect::ForgetOrder
    } else if frob_core::planted!(frob_lie::planted::CATALOG, "nc-0470") {
        Defect::BadConstant
    } else {
        Defect::None
    }
}

fn subject() -> impl Classifier {
    live_c01::Production(plant())
}

fn samples() -> impl FnMut() -> i128 {
    let mut state =
        std::env::var("FROB_TEST_SEED").map_or(0, |v| v.parse::<u64>().expect("decimal seed"));
    move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        i128::from(state >> 32)
    }
}

fn identities(a: Screw, b: Screw, c: Screw) {
    let comm = |x, y| bracket(x, y, plant());
    assert_eq!(plus(comm(a, b), comm(b, a)), [O; 6]);
    assert_eq!(
        plus(
            comm(a, comm(b, c)),
            plus(comm(b, comm(c, a)), comm(c, comm(a, b)))
        ),
        [O; 6],
        "Jacobi on {a:?}, {b:?}, {c:?}"
    );
}

#[test]
fn s1_bracket_identities() {
    // Trilinearity reduces the polynomial identity to these 216 coefficients.
    let basis = &canonical()[11].1;
    for &a in basis {
        for &b in basis {
            for &c in basis {
                identities(a, b, c);
            }
        }
    }
    let mut next = samples();
    let mut random = || std::array::from_fn(|_| q(next() % 17 - 8, next() % 7 + 1));
    for _ in 0..1000 {
        identities(random(), random(), random());
    }
}

fn classes(subject: &impl Classifier) {
    assert!(
        classification_law(subject),
        "mixed span, universal or canonical classification"
    );
    for (expected, basis) in canonical() {
        for i in 0..4 {
            let g = if i == 0 {
                ID
            } else {
                Pose {
                    p: [q(i, 2), q(-3, i), I],
                    ..Pose::turn((i - 1) as usize, q(i, 5))
                }
            };
            let mut input: Vec<_> = basis.iter().map(|&s| g.adjoint(s)).collect();
            let cert = subject.classify(&input).expect("conjugate basis");
            assert_eq!(cert.class, expected);
            assert!(cert.product.is_none() && check(&input, &cert));
            if matches!(expected, Class::Helix | Class::TranslatingScrew) {
                assert_eq!(cert.pitch, Some(q(2, 3)));
            }
            input.reverse();
            assert_eq!(subject.classify(&input).expect("reversed basis"), cert);
            if let Some(&v) = input.first() {
                input.push(scale(q(-3, 5), v));
                assert_eq!(subject.classify(&input).expect("dependent row"), cert);
            }
        }
    }
}

#[test]
fn s2_closure_and_class() {
    classes(&subject());
}

#[test]
fn s3_subgroup_composition() {
    let mut next = samples();
    for (class, _) in canonical() {
        for i in 0..1000 {
            if matches!(class, Class::Helix | Class::TranslatingScrew) {
                let mut angle = || ((next() % 601) - 300) as f64 / 100.;
                composition::pitch_pair(angle(), angle(), class == Class::TranslatingScrew);
            } else {
                let mut coordinates = || std::array::from_fn(|_| q(next() % 9 - 4, next() % 5 + 1));
                assert!(
                    composition::exact_pair(
                        class,
                        coordinates(),
                        coordinates(),
                        frob_core::planted!(frob_lie::planted::CATALOG, "nc-0469")
                    ),
                    "exact {class:?} at pair {i}"
                );
            }
        }
    }
    writeln!(std::io::stdout().lock(), "C01_COMPOSE exact=10000 f64=2000")
        .expect("emit composition counts for spec_c01.sh");
}

#[test]
fn s4_universal_is_product() {
    let mut input = universal();
    for _ in 0..2 {
        let cert = subject().classify(&input).expect("universal joint");
        assert_eq!(cert.product.as_deref(), Some(&input[..]));
        assert_eq!(cert.class, Class::Sphere);
        assert_eq!(cert.basis.len(), 3);
        assert!(check(&input, &cert));
        input.reverse();
    }
}

fn report(name: &str, m: Mobility, n: usize) {
    let lattice = m
        .lattice
        .map_or_else(|| "undecided".to_owned(), |d| d.to_string());
    writeln!(
        std::io::stdout().lock(),
        "C01_{name} mobility={} rank={} count={} lattice={lattice} samples={n}",
        m.mobility,
        m.rank,
        m.count
    )
    .expect("emit mobility counts for spec_c01.sh");
}

#[test]
fn s5_sarrus() {
    let m = sarrus(plant(), false);
    assert_eq!(m, SARRUS, "docs/derivations/sarrus.md");
    assert_eq!(sarrus(plant(), true), m);
    report("SARRUS", m, 1);
}

#[test]
fn s6_bennett() {
    let mut admitted = Vec::new();
    for u in SAMPLES {
        let m = bennett(q(u, 1), q(5, u), plant(), false)
            .unwrap_or_else(|| panic!("docs/derivations/bennett.md: open loop at {u}"));
        assert_eq!(m, BENNETT, "docs/derivations/bennett.md at {u}");
        assert_eq!(bennett(q(u, 1), q(5, u), plant(), true), Some(m));
        assert_eq!(bennett(q(u, 1), q(6, u), plant(), false), None);
        admitted.push(m);
    }
    assert_eq!(admitted.len(), 5);
    report("BENNETT", admitted[0], admitted.len());
}

#[test]
fn s7_lower_pairs() {
    use Class::*;
    let rz = axis(Z, ZERO);
    let tz = screw(ZERO, Z);
    let cases = [
        ("revolute", vec![rz], Rotation),
        ("prismatic", vec![tz], Line),
        ("helical", vec![screw(Z, scale(q(-1, 2), Z))], Helix),
        ("cylindrical", vec![rz, tz], Cylinder),
        ("planar", vec![rz, screw(ZERO, X), screw(ZERO, Y)], Planar),
        ("spherical", vec![rz, axis(X, ZERO), axis(Y, ZERO)], Sphere),
    ];
    for (name, input, expected) in cases {
        let cert = subject().classify(&input).expect("lower pair");
        assert_eq!(cert.class, expected, "{name}");
        assert!(cert.product.is_none() && check(&input, &cert), "{name}");
    }
}

#[test]
fn t11_certificate_roundtrip() {
    // A purported closed basis with angular rank two has no table row.
    let error = invariants(&universal(), Defect::None).unwrap_err();
    assert_eq!(error.dimensions, (2, 2, 0));
    let mixed = [axis(X, ZERO), screw(ZERO, Y)];
    assert_eq!(
        invariants(&mixed, Defect::None).unwrap_err().dimensions,
        (2, 1, 1)
    );
    for (_, input) in canonical() {
        let mut cert = subject().classify(&input).expect("canonical basis");
        assert!(check(&input, &cert));
        if let Some(row) = cert.constants.first_mut() {
            row[0] = row[0] + I;
            assert!(!check(&input, &cert));
        }
    }
    let input = universal();
    let mut c = subject().classify(&input).expect("ordered product");
    assert!(check(&input, &c));
    c.product = None;
    assert!(!check(&input, &c));
}
