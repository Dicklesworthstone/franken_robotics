use super::*;

fn field(t: &SymmetryInput<Q>, label: &str, path: &str, numeric: bool) {
    let g = survey(t, &mut Budget::default(), label, 1);
    for signs in [[1, -1, 1], [-1, 1, 1], [-1, -1, 1]] {
        let transform = diagonal(signs);
        let bad = g.rejected.iter().find(|r| r.transform == transform);
        assert!(bad.is_some(), "missing {signs:?} in {:?}", g.rejected);
        let bad = bad.unwrap();
        assert_eq!(bad.first.path, path, "{bad:?}");
        assert_ne!(bad.first.observed, bad.first.required);
        assert_eq!(bad.first.size.is_some(), numeric);
        if let Some(size) = &bad.first.size {
            assert!(size[0] > q(0))
        }
    }
    writeln!(
        io::stdout().lock(),
        "mechanical_break fixture={label} path={path} removed=3"
    )
    .unwrap();
}

#[test]
fn first_mismatch_material() {
    let mut t = legs(true, false);
    t.bodies[1].cards.interface = hash_blob(b"steel sole");
    field(&t, "sole", "bodies[1].interface", false)
}

#[test]
fn first_mismatch_reversed_gear() {
    let mut t = legs(true, false);
    let drive = t.joints[0].basis[0].drive.as_mut().unwrap();
    drive.ratio = q(-17);
    field(&t, "gear", "coordinates[0].signed_ratio", true);
    t.joints[0].basis[0].drive.as_mut().unwrap().orientation = -1;
    let g = exact(&t);
    assert_eq!(g.group.order(), 4);
    let m = image(&g, [1, -1, 1]);
    assert_eq!(m.motors.signs[0], -m.coordinates.signs[0]);
}

#[test]
fn first_mismatch_limit() {
    let mut t = legs(true, false);
    t.joints[0].basis[0].limits[0] = q(0);
    field(&t, "limits", "coordinates[0].limits[0]", true);
}

#[test]
fn first_mismatch_mass() {
    let mut t = legs(true, false);
    t.bodies[1].inertia[3][3] = "1000001/1000000".parse().unwrap();
    field(&t, "mass", "bodies[1].inertia[3][3]", true);
}

#[test]
fn gamma_mech_tiny_exact_asymmetry() {
    let mut t = legs(true, false);
    let mut f = Budget::default();
    let mount = [q(3), "2000000000001/1000000000000".parse().unwrap(), q(0)];
    let pose = shift(&mut f, mount.clone());
    t.reference[1] = pose.clone();
    t.joints[0].mount = mount;
    for c in &mut t.joints[0].basis {
        c.screw.linear = [0; 3].map(q);
        c.screw = transform_screw(&mut f, &pose, &c.screw).unwrap();
    }
    let exact = survey(&t, &mut f, "tiny", 1);
    assert_eq!(exact.route, Route::ExactField);
    t.source = Source::Imported {
        tolerance: "1/1000000000".parse().unwrap(),
    };
    let tolerant = survey(&t, &mut f, "tiny-imported", 4);
    assert_ne!(tolerant.elements.len(), exact.elements.len());
    assert_eq!(
        tolerant.verify_against(&t, &mut f).unwrap(),
        EvidenceClass::Tested
    );
}

#[test]
fn omitted_parity_drops_both_mirrors() {
    let t = legs(true, false);
    let g = exact(&t);
    let mut kept = 0;
    for e in &g.elements {
        let mut admissible = true;
        for (i, &j) in e.joints.iter().enumerate() {
            for k in 0..3 {
                let original = &t.joints[i].basis[k];
                let declared = &t.joints[usize::from(j)].basis[k];
                let polar = e
                    .transform
                    .polar(&mut Budget::default(), &original.screw.angular)
                    .unwrap();
                let wrong = if polar == declared.screw.angular {
                    1
                } else {
                    -1
                };
                let correct = e.coordinates.signs[i * 3 + k];
                assert_eq!(wrong, e.transform.determinant() * correct);
                if wrong < 0 && original.limits != [-1, 1].map(q) {
                    admissible = false
                }
            }
        }
        assert_eq!(admissible, e.transform.determinant() > 0);
        kept += usize::from(admissible);
    }
    assert_eq!((g.group.order(), kept), (4, 2));
}

#[test]
fn connections_constraints_and_replay_are_binding() {
    let mut t = legs(true, false);
    let mut g = exact(&t);
    g.elements[1].motors.signs[0] *= -1;
    assert!(g.verify_against(&t, &mut Budget::default()).is_err());
    t.bus.remove(&(0, 1));
    let g = exact(&t);
    assert_eq!(g.group.order(), 1);
    assert!(g.rejected.iter().any(|r| r.first.path == "bus"));
    t.bus.insert((0, 1));
    t.constraints.insert((1, 2, hash_blob(b"tie rod")));
    let g = exact(&t);
    assert_eq!(g.group.order(), 2);
    assert!(g.rejected.iter().any(|r| r.first.path == "constraints"));
}

#[test]
fn incomplete_basis_or_non_involutive_limit_permutation_refused() {
    let mut t = legs(true, false);
    t.joints[0].basis.swap(0, 1);
    let g = exact(&t);
    assert_eq!(g.group.order(), 4);
    assert_eq!(image(&g, [1, -1, 1]).coordinates.perm[..3], [4, 3, 5]);
    t.joints[0].basis[1] = t.joints[0].basis[2].clone();
    assert!(matches!(
        t.discover(&mut Budget::default()),
        Err(Error::Invalid("dependent screw basis"))
    ));
}
