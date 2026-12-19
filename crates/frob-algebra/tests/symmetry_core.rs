//! Mechanical discovery on independently constructed synthetic trees.

use frob_algebra::{
    field::{Cyclotomic, CyclotomicField, ExactIsometry as Iso},
    symmetry::*,
};
use frob_core::{
    evidence::EvidenceClass,
    exact::{Budget, Rational as Q, linalg::Field},
    id::hash_blob,
};
use std::{
    array::from_fn,
    collections::BTreeSet,
    io::{self, Write},
    time::Instant,
};

#[path = "symmetry_core/fixtures.rs"]
mod fixtures;
#[path = "symmetry_core/mutations.rs"]
mod mutations;
#[path = "symmetry_core/roots.rs"]
mod roots;
use fixtures::*;

fn survey<F: Geometry>(
    tree: &SymmetryInput<F::Element>,
    field: &mut F,
    name: &str,
    order: usize,
) -> MechGroup<F::Element>
where
    F::Element: std::fmt::Debug,
{
    let start = Instant::now();
    let result = tree.discover(field).unwrap();
    let us = start.elapsed().as_micros();
    writeln!(io::stdout().lock(),
        "mechanical fixture={name} source=synthetic expected={order} found={} candidates={} survivors={} peak_bits={} wall_us={us}",
        result.group.order(),result.candidates,result.elements.len(),result.peak_bits).unwrap();
    assert_eq!(result.group.order(), order, "{name}: {:?}", result.rejected);
    assert_eq!(result.elements.len(), order);
    assert_eq!(result.group.table().len(), order);
    assert_eq!(result.group.classes().len(), result.characters.len());
    result.group.characters().unwrap().verify().unwrap();
    assert!(
        result
            .elements
            .iter()
            .all(|x| Iso::is_orthogonal(field, x.transform.linear()).unwrap())
    );
    result
}

fn exact(t: &SymmetryInput<Q>) -> MechGroup<Q> {
    t.discover(&mut Budget::default()).unwrap()
}

fn image(g: &MechGroup<Q>, signs: [i64; 3]) -> &Element<Q> {
    g.elements
        .iter()
        .find(|e| e.transform == diagonal(signs))
        .unwrap()
}

#[test]
fn gamma_mech_quadruped_c2xc2() {
    let t = legs(true, false);
    let g = survey(&t, &mut Budget::default(), "quad", 4);
    for (s, perm) in [
        ([1, 1, 1], [0, 1, 2, 3, 4]),
        ([1, -1, 1], [0, 2, 1, 4, 3]),
        ([-1, 1, 1], [0, 3, 4, 1, 2]),
        ([-1, -1, 1], [0, 4, 3, 2, 1]),
    ] {
        assert_eq!(image(&g, s).bodies, perm)
    }
    assert_eq!(g.group.classes().len(), 4);
    assert_eq!(g.group.exponent(), 2);
    assert_eq!(
        g.verify_against(&t, &mut Budget::default()).unwrap(),
        EvidenceClass::Certified
    );
}

#[test]
fn gamma_mech_hexapod_d6_and_c6() {
    let mut f = CyclotomicField::<12>::new(Budget::default()).unwrap();
    for (handed, name, n) in [(false, "hex", 12), (true, "handed", 6)] {
        let tree = radial(6, handed, &mut f);
        let g = survey(&tree, &mut f, name, n);
        assert_eq!(g.candidates, 240);
        assert_eq!(g.group.exponent(), 6);
        assert_eq!(
            g.elements
                .iter()
                .filter(|e| e.transform.determinant() == 1)
                .count(),
            6
        );
        let mut fixed = tree.clone();
        fixed.base = Base::Fixed;
        let h = fixed.discover(&mut f).unwrap();
        assert_eq!(g.elements, h.elements);
        assert_eq!(g.group.table(), h.group.table());
        assert_eq!(g.canonical, h.canonical);
        assert_eq!(g.rejected, h.rejected);
    }
}

#[test]
fn gamma_mech_biped_c2_axis_permutations() {
    let g = survey(&legs(false, false), &mut Budget::default(), "biped", 2);
    assert_eq!(g.candidates, 48);
    assert_eq!(image(&g, [1, -1, 1]).joints, [1, 0]);
}

#[test]
fn gamma_mech_asymmetric_trivial() {
    let mut tree = legs(true, false);
    tree.bodies[1].cards.region = hash_blob(b"leg-length+1/1000");
    survey(&tree, &mut Budget::default(), "long-leg", 1);
}

#[test]
fn candidate_count_bound() {
    for quad in [true, false] {
        let g = exact(&legs(quad, false));
        assert_eq!(g.candidates, 48);
        assert!(
            g.elements.iter().all(|e| Iso::is_orthogonal(
                &mut Budget::default(),
                e.transform.linear()
            )
            .unwrap())
        );
    }
}

#[test]
fn joint_signs_under_sagittal_mirror() {
    for mirrored in [false, true] {
        let g = exact(&legs(true, mirrored));
        let op = image(&g, [1, -1, 1]);
        let expected = if mirrored { [1, 1, 1] } else { [-1, 1, -1] };
        for j in 0..4 {
            assert_eq!(op.coordinates.signs[j * 3..j * 3 + 3], expected);
            assert_eq!(op.motors.signs[j * 3..j * 3 + 3], expected);
        }
    }
}

#[test]
fn continuous_stabilizer_reported() {
    let mut f = Budget::default();
    let mut t = empty(&f);
    t.bodies[0].axial = true;
    let mut arm = body(Some(0), b"axial-limb", q(0), q(1));
    arm.axial = true;
    t.bodies.push(arm);
    let mount = [0, 0, 1].map(q);
    t.reference.push(shift(&mut f, mount.clone()));
    t.joints.push(JointRec {
        child: 1,
        class: hash_blob(b"axial"),
        pitch: q(0),
        mount,
        basis: vec![],
    });
    t.base = Base::Fixed;
    let g = exact(&t);
    assert_eq!(g.continuous_axis, Some([0, 0, 1].map(q)));
    assert_eq!(g.group.order(), 1);
    t.principal_frame = Iso::new(
        &mut f,
        [[0, 1, 0], [0, 0, 1], [1, 0, 0]].map(|row| row.map(q)),
        [0; 3].map(q),
    )
    .unwrap();
    assert_eq!(exact(&t).continuous_axis, Some([0, 0, 1].map(q)));
    t.constructors.push(DeclaredGenerator {
        transform: diagonal([-1, -1, 1]),
        images: vec![0, 1],
    });
    let g = survey(&t, &mut f, "axial", 2);
    assert_eq!(g.route, Route::Construction);
    t.bodies[1].inertia[1][1] = q(2);
    assert_eq!(exact(&t).continuous_axis, None);
}

#[test]
fn routes_construction_exact_tolerance() {
    let mut t = legs(true, false);
    let g = exact(&t);
    assert_eq!(g.route, Route::ExactField);
    for signs in [[1, -1, 1], [-1, 1, 1]] {
        let e = image(&g, signs);
        t.constructors.push(DeclaredGenerator {
            transform: e.transform.clone(),
            images: e.bodies.clone(),
        });
    }
    let h = exact(&t);
    assert_eq!(h.route, Route::Construction);
    assert!(h.elements.iter().all(|e| e.route == Route::Construction));
    assert_eq!(h.group.order(), g.group.order());
    let tolerance = Q::from_f64(1e-9, &mut Budget::default()).unwrap();
    t.source = Source::Imported {
        tolerance: tolerance.clone(),
    };
    let imported = exact(&t);
    assert_eq!(imported.route, Route::Tolerance(tolerance));
    assert_eq!(
        imported.verify_against(&t, &mut Budget::default()).unwrap(),
        EvidenceClass::Tested
    );
    t.constructors[0].images.swap(2, 3);
    assert!(
        matches!(t.discover(&mut Budget::default()),Err(Error::Assertion(m)) if m.path=="constructors[0].images")
    );
}

#[test]
fn radial_13_refused_214() {
    let mut f = CyclotomicField::<52>::new(Budget::default()).unwrap();
    let tree = radial(13, true, &mut f);
    let error = tree.discover(&mut f).unwrap_err();
    assert_eq!(error.refusal(), Some("FROB-REF-214"));
    let Error::Unsupported {
        order,
        generators,
        repairs,
        subgroup,
    } = error
    else {
        panic!("wrong exception")
    };
    assert_eq!(order, 13);
    assert_eq!(generators.len(), 1);
    assert_eq!(
        generators[0]
            .iter()
            .enumerate()
            .filter(|&(i, &j)| i != usize::from(j))
            .count(),
        13
    );
    assert_eq!(subgroup, "identity");
    assert_eq!(
        repairs,
        [
            "For unsupported groups, construct the symmetry with mirror or radial",
            "Use the tolerance route labelled Tested",
            "Restrict to the supported subgroup named in the reply",
            "Use augmentation without tying",
        ]
    );
}

#[test]
fn corrupt_topology_and_truncated_budget_refused() {
    let mut tree = legs(true, false);
    tree.bodies[1].parent = Some(2);
    tree.bodies[2].parent = Some(1);
    assert!(matches!(
        tree.discover(&mut Budget::default()),
        Err(Error::Invalid(_))
    ));
    let mut tree = legs(true, false);
    tree.bodies[1].inertia[0][0] = q(65537);
    let error = tree
        .discover(&mut Budget::new("moment", "unit", 16))
        .unwrap_err();
    assert_eq!(error.refusal(), Some("FROB-REF-215"));

    let mut bad_axes = legs(false, false);
    bad_axes.bodies[0].inertia[0][1] = "1/5".parse().unwrap();
    bad_axes.bodies[0].inertia[1][0] = "1/5".parse().unwrap();
    assert!(matches!(
        bad_axes.discover(&mut Budget::default()),
        Err(Error::Invalid(
            "principal axes do not diagonalize the central inertia"
        ))
    ));
}
