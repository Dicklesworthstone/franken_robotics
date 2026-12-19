//! Real Fourier modes on signed rotation-only orbits.
#![forbid(unsafe_code)]

use frob_algebra::{DenseMatrix, SignedPermOp, reynolds::cyclic_projectors};

// Conjugate a regular orbit by an encoder-sign matrix. An odd cycle
// has a positive wrap sign, which detects ignoring the inverse index.
fn orbit(n: usize) -> Vec<SignedPermOp> {
    (0..n)
        .map(|turn| {
            let perm: Vec<_> = (0..n).map(|i| (i + turn) % n).collect();
            let signs = perm
                .iter()
                .enumerate()
                .map(|(i, &dst)| if (i + dst).is_multiple_of(2) { 1 } else { -1 })
                .collect();
            SignedPermOp::new(perm, signs).unwrap()
        })
        .collect()
}

#[test]
fn signed_c3_combines_conjugates_once() {
    let mut ops = orbit(3);
    let modes = cyclic_projectors(&ops).unwrap();
    assert_eq!(modes.len(), 2);
    assert_eq!(modes[0].subspace_dim, 1);
    assert_eq!(modes[1].subspace_dim, 2);
    assert_eq!(modes[1].irrep_name, "pair-1");
    for i in 0..3 {
        for j in 0..3 {
            let constant = if (i + j) % 2 == 0 { 1. / 3. } else { -1. / 3. };
            assert!((modes[0].projector.get(i, j) - constant).abs() < 1e-14);
            let complement = if i == j { 1. - constant } else { -constant };
            assert!((modes[1].projector.get(i, j) - complement).abs() < 1e-14);
        }
    }
    ops[2].signs[1] *= -1;
    assert!(cyclic_projectors(&ops).is_err());
    ops[2].perm[0] = 9;
    assert!(cyclic_projectors(&ops).is_err());
    assert!(cyclic_projectors(&ops[0..2]).is_err());
}

#[test]
fn signed_rotation_orbits_have_complete_orthogonal_subspaces() {
    for n in 3..=12 {
        let ops = orbit(n);
        let modes = cyclic_projectors(&ops).unwrap();
        assert_eq!(modes.len(), 1 + n / 2);
        let rotation = ops[1].try_to_matrix().unwrap();
        let mut rank = 0;
        let mut total = DenseMatrix::zeros(n, n);
        for (k, mode) in modes.iter().enumerate() {
            let expected = if k == 0 || 2 * k == n { 1 } else { 2 };
            assert_eq!(mode.subspace_dim, expected);
            rank += expected;
            let p = &mode.projector;
            let q = &mode.basis;
            let qqt = q.matmul(&q.transpose()).unwrap();
            assert!(qqt.sub(p).unwrap().frobenius_norm() < 1e-12);
            let left = rotation.matmul(p).unwrap();
            let right = p.matmul(&rotation).unwrap();
            assert!(left.sub(&right).unwrap().frobenius_norm() < 1e-12);
            for previous in &modes[..k] {
                assert!(p.matmul(&previous.projector).unwrap().frobenius_norm() < 1e-12);
            }
            for i in 0..n {
                for j in 0..n {
                    total.set(i, j, total.get(i, j) + p.get(i, j));
                }
            }
        }
        assert_eq!(rank, n);
        assert!(
            total
                .sub(&DenseMatrix::identity(n))
                .unwrap()
                .frobenius_norm()
                < 1e-12
        );
    }
}
