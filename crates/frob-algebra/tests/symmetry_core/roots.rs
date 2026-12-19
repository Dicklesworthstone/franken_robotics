use super::*;

fn check_chain(g: &MechGroup<Q>, n: usize) {
    assert_eq!(g.group.order(), 4);
    assert_eq!(g.group.exponent(), 2);
    let reverse = (0..n - 1).rev().map(|i| i as u16).collect::<Vec<_>>();
    let forward = (0..n - 1).map(|i| i as u16).collect::<Vec<_>>();
    let half = image(g, [-1, -1, 1]);
    let transverse = image(g, [-1, 1, 1]);
    let containing = image(g, [1, -1, 1]);
    assert_eq!(half.joints, reverse);
    assert_eq!(transverse.joints, reverse);
    assert_eq!(containing.joints, forward);
    assert_eq!(half.coordinates.signs, vec![-1; n - 1]);
    assert_eq!(transverse.coordinates.signs, vec![1; n - 1]);
    assert_eq!(containing.coordinates.signs, vec![-1; n - 1]);
    // Omitting the parent/child exchange would give these two wrong signs.
    for e in [half, transverse] {
        assert_ne!(e.coordinates.signs, vec![e.transform.determinant(); n - 1]);
        for (i, &j) in e.bodies.iter().enumerate() {
            assert_eq!(usize::from(j), n - 1 - i)
        }
    }
}

#[test]
fn gamma_mech_free_chain_root_moving() {
    let g = survey(&chain(9, 0), &mut Budget::default(), "free-nine", 4);
    check_chain(&g, 9);
}

#[test]
fn gamma_mech_fixed_chain_keeps_root() {
    let mut t = chain(9, 0);
    let free = exact(&t);
    t.base = Base::Fixed;
    let fixed = survey(&t, &mut Budget::default(), "fixed-nine", 2);
    assert_eq!(image(&fixed, [1, -1, 1]).coordinates.signs, [-1; 8]);
    assert!(fixed.elements.iter().all(|e| e.bodies[0] == 0));
    assert_ne!(
        fixed.group.order(),
        free.group.order(),
        "the never-reroot mutant must lose two elements"
    );
}

#[test]
fn gamma_mech_chain_lengthened_root() {
    let mut t = chain(9, 0);
    t.bodies[0].cards.region = hash_blob(b"cart-length+1/1000");
    let g = survey(&t, &mut Budget::default(), "long-root", 2);
    for signs in [[-1, -1, 1], [-1, 1, 1]] {
        let bad = g
            .rejected
            .iter()
            .find(|r| r.transform == diagonal(signs))
            .unwrap();
        assert_eq!(bad.first.path, "bodies[0].region");
        assert_ne!(bad.first.observed, bad.first.required);
    }
}

#[test]
fn gamma_mech_even_chain_joint_centre() {
    let g = survey(&chain(8, 0), &mut Budget::default(), "free-eight", 4);
    check_chain(&g, 8);
    for signs in [[-1, -1, 1], [-1, 1, 1]] {
        assert_eq!(image(&g, signs).bodies[3..5], [4, 3]);
    }
}

#[test]
fn rerooting_identity_on_centred_trees() {
    for quad in [true, false] {
        let mut t = legs(quad, false);
        let g = exact(&t);
        t.base = Base::Fixed;
        let h = exact(&t);
        assert_eq!(g.elements, h.elements);
        assert_eq!(g.candidates, h.candidates);
        assert_eq!(g.rejected, h.rejected);
        assert_eq!(g.canonical, h.canonical);
        assert_eq!(g.group.table(), h.group.table());
        assert_eq!(g.characters, h.characters);
    }
}

#[test]
fn reroot_metamorphic() {
    let reference = exact(&chain(9, 0));
    for root in 0..9 {
        let current = exact(&chain(9, root));
        assert_eq!(current.group.order(), reference.group.order());
        assert_eq!(current.canonical, reference.canonical);
        for e in &current.elements {
            let old = reference
                .elements
                .iter()
                .find(|p| p.transform == e.transform)
                .unwrap();
            assert_eq!(e.bodies, old.bodies);
            assert_eq!(e.joints, old.joints);
            for (i, &j) in e.joints.iter().enumerate() {
                let exchanged = (i < root) ^ (usize::from(j) < root);
                assert_eq!(
                    e.coordinates.signs[i],
                    old.coordinates.signs[i] * if exchanged { -1 } else { 1 }
                );
            }
        }
    }
}

#[test]
fn canonical_form_isomorphic_subtrees() {
    let mut t = legs(true, false);
    let first = exact(&t);
    t.joints.reverse();
    let second = exact(&t);
    assert_eq!(first.canonical, second.canonical);
    assert_eq!(first.subtree_codes, second.subtree_codes);
    assert!(
        first.subtree_codes[1..]
            .windows(2)
            .all(|pair| pair[0] == pair[1])
    );
    let labels = [0, 3, 1, 4, 2];
    let old_bodies = t.bodies.clone();
    for (k, &i) in labels.iter().enumerate() {
        t.bodies[i] = old_bodies[k].clone()
    }
    let old = t.reference.clone();
    for (i, &j) in labels.iter().enumerate() {
        t.reference[j] = old[i].clone()
    }
    for j in &mut t.joints {
        j.child = labels[j.child]
    }
    let renamed = exact(&t);
    assert_eq!(first.canonical, renamed.canonical);
    for e in &first.elements {
        let image = renamed
            .elements
            .iter()
            .find(|p| p.transform == e.transform)
            .unwrap();
        for (i, &j) in e.bodies.iter().enumerate() {
            assert_eq!(usize::from(image.bodies[labels[i]]), labels[usize::from(j)])
        }
    }
}

#[test]
fn central_colours_ignore_independent_frame_changes() {
    let mut t = legs(true, false);
    let reference = exact(&t);
    let mut f = Budget::default();
    for i in 1..t.bodies.len() {
        let d = shift(&mut f, [i as i64, 2 * i as i64, 3 * i as i64].map(q));
        let r = diagonal([-1, -1, 1]);
        let g = d.compose(&mut f, &r).unwrap();
        let inv = g.inverse(&mut f).unwrap();
        let b = &mut t.bodies[i];
        b.inertia = transform_inertia(&mut f, &g, &b.inertia).unwrap();
        t.reference[i] = t.reference[i].compose(&mut f, &inv).unwrap();
    }
    // Origin-based colouring would split every site by the trace of J.
    let traces = t
        .bodies
        .iter()
        .skip(1)
        .map(|b| (0..4).fold(q(0), |x, i| x.plus(&b.inertia[i][i], &mut f).unwrap()))
        .collect::<BTreeSet<_>>();
    assert_eq!(traces.len(), 4);
    let g = exact(&t);
    assert_eq!(reference.subtree_codes, g.subtree_codes);
    assert_eq!(reference.canonical, g.canonical);
    assert_eq!(reference.elements, g.elements);
    assert_eq!(g.group.order(), 4);
}
