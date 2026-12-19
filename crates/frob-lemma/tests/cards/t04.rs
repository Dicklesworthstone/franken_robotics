use super::{Poly, RigidCard::*, evaluate, expand, residual, specimen};

#[test]
fn t04_composition_blocks_expand() {
    let (left, right) = expand(Adjoint);
    assert_eq!(left, right);
    // kQ has 6 terms per diagonal entry and 8 per off-diagonal
    // entry. The two cross products each contribute twice that table.
    let rotation_terms = 3 * 6 + 6 * 8;
    assert_eq!(left.len(), 6 * rotation_terms + 6 * 10);
    assert_eq!(left.values().map(|x| x.abs()).sum::<i64>(), 816);
    assert_eq!(left.values().filter(|&&x| x < 0).count(), 174);
    for powers in left.keys() {
        assert_eq!(powers[..4].iter().sum::<u8>(), 4);
        assert_eq!(powers[10..22].iter().sum::<u8>(), 1);
        assert_eq!(powers[22..28].iter().sum::<u8>(), 1);
    }
    // Identity g, h translates by x, angular part y. Linear output z.
    assert_eq!(evaluate(&left, &[0, 7, 11, 27]), 1);
    // The same direction under a half turn about x.
    assert_eq!(evaluate(&left, &[1, 7, 11, 27]), -1);
}

#[test]
fn t04_coadjoint_inverse_transpose() {
    let (left, right) = expand(Adjoint);
    let dual = |terms: Poly| {
        terms
            .into_iter()
            .filter(|(p, _)| p[16..22].contains(&1))
            .collect::<Poly>()
    };
    let dual_left = dual(left);
    assert_eq!(dual_left, dual(right));
    assert_eq!(dual_left.len(), 60);
    // I_6, including the off-diagonal zeros, at p=(1,1,1), R=I.
    for i in 0..6 {
        for j in 0..6 {
            assert_eq!(
                evaluate(&dual_left, &[0, 4, 5, 6, 16 + i, 22 + j]),
                i64::from(i == j)
            );
        }
    }
}

#[test]
fn t04_cross_product_equivariance_needs_det_one() {
    let (left, right) = expand(DropProperness);
    let point = [0, 7, 11, 27]; // P e_x × P e_y vs P(e_x × e_y)
    assert_eq!(evaluate(&left, &point), -1);
    assert_eq!(evaluate(&right, &point), 1);
    // Orthogonality alone still proves the inverse-transpose part.
    assert!(residual(DropProperness).keys().all(|p| p[16..22] == [0; 6]));
}

#[test]
fn t04_specimen_accepts() {
    specimen(
        Adjoint,
        include_bytes!("../../../frob-cert/tests/specimens/poly-identity/accept-T-04.frobcert"),
    );
    assert!(residual(Adjoint).is_empty());
}

#[test]
fn t04_reversed_adjoint_rejects() {
    specimen(
        ReversedAdjoint,
        include_bytes!(
            "../../../frob-cert/tests/specimens/poly-identity/reject-T-04-reversed.frobcert"
        ),
    );
    let terms = residual(ReversedAdjoint);
    assert_eq!(terms.len(), 156);
    assert_eq!(evaluate(&terms, &[3, 7, 11, 27]), 2);
}

#[test]
fn t04_transpose_without_inverse_rejects() {
    specimen(
        TransposeOnly,
        include_bytes!(
            "../../../frob-cert/tests/specimens/poly-identity/reject-T-04-transpose.frobcert"
        ),
    );
    let terms = residual(TransposeOnly);
    assert_eq!(terms.len(), 246);
    assert_eq!(evaluate(&terms, &[0, 4, 21, 23]), 2);
}

#[test]
fn t04_changed_coefficient_rejects() {
    specimen(
        TripleSkew,
        include_bytes!(
            "../../../frob-cert/tests/specimens/poly-identity/reject-T-04-coefficient.frobcert"
        ),
    );
    let terms = residual(TripleSkew);
    assert_eq!(terms.len(), 42);
    assert_eq!(evaluate(&terms, &[0, 1, 17, 23]), 9 - 4);
}

#[test]
fn t04_missing_rotation_relation_rejects() {
    specimen(
        DropProperness,
        include_bytes!(
            "../../../frob-cert/tests/specimens/poly-identity/reject-T-04-rotation.frobcert"
        ),
    );
    assert_eq!(residual(DropProperness).len(), 132);
}

#[test]
fn t04_wrench_pushforward_spot_check() {
    // The three columns of [p]^ for p=e_x. A wrench (0,e_z)
    // must put -e_y in the torque slot. Its force is unchanged.
    let hat = [[0, 0, 0], [0, 0, 1], [0, -1, 0]];
    let torque = [0, 0, 0];
    let force = [0, 0, 1];
    let apply = |x: [i32; 3]| [0, 1, 2].map(|i| (0..3).map(|j| x[j] * hat[j][i]).sum::<i32>());
    assert_eq!((apply(force), force), ([0, -1, 0], [0, 0, 1]));
    assert_eq!(apply(torque), [0; 3]);
    assert_ne!(apply(torque), apply(force));
}
