#![forbid(unsafe_code)]

//! Owned integration tests for `frob-contact` Lorentz-cone SOCP, Woodbury Delassus,
//! and Cache-Oblivious vEB BVH broadphase (`RCB-07B`).

use frob_algebra::{DenseMatrix, solve_dense};
use frob_contact::{
    Aabb3, ContactProblem, ContactSolverError, VebBvh, brute_force_pairs, solve_lorentz_socp,
    woodbury_rank1_update,
};

#[test]
fn lorentz_cone_is_isotropic_across_all_36_headings_unlike_pyramid() {
    let mu = 0.70;
    let mut ref_norm: Option<f64> = None;
    for deg in (0..360).step_by(10) {
        let th = (deg as f64).to_radians();
        let prob = ContactProblem {
            v_free: [-1.0, 2.5 * th.cos(), 2.5 * th.sin()],
            delassus: [[0.5, 0.0, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, 0.5]],
            mu,
            restitution: 0.0,
        };
        let sol = solve_lorentz_socp(prob, 200, 1e-12).expect("SOCP solve");
        assert!(sol.impulse.in_lorentz_cone(mu, 1e-10));
        assert!(sol.friction_dissipation_j >= 0.0);
        assert!(sol.impact_dissipation_j >= 0.0);
        let t_norm = sol.impulse.tangent_norm();
        if let Some(rn) = ref_norm {
            assert!(
                (t_norm - rn).abs() < 1e-10,
                "heading {deg} deg anisotropy: {t_norm} vs {rn}"
            );
        } else {
            ref_norm = Some(t_norm);
        }
    }
}

#[test]
fn woodbury_rank1_update_matches_direct_dense_inverse_to_1e12() {
    let mut a = DenseMatrix::zeros(3, 3);
    let rows = [[4.0, 0.5, -0.2], [0.5, 3.0, 0.4], [-0.2, 0.4, 2.5]];
    for (i, r) in rows.iter().enumerate() {
        for (j, &v) in r.iter().enumerate() {
            a.set(i, j, v);
        }
    }
    // Build A^{-1} column by column via dense solve
    let mut a_inv = DenseMatrix::zeros(3, 3);
    for c in 0..3 {
        let mut e = [0.0; 3];
        e[c] = 1.0;
        let col = solve_dense(&a, &e).expect("inv col");
        for (r, &v) in col.iter().enumerate() {
            a_inv.set(r, c, v);
        }
    }
    let u = [0.6, -0.3, 0.9];
    let v = [0.4, 0.7, -0.2];
    let updated_inv = woodbury_rank1_update(&a_inv, &u, &v).expect("woodbury update");

    // Verify (A + u v^T) * updated_inv == I to < 1e-12
    let mut a_plus = a.clone();
    for (i, &ui) in u.iter().enumerate() {
        for (j, &vj) in v.iter().enumerate() {
            a_plus.set(i, j, a_plus.get(i, j) + ui * vj);
        }
    }
    let prod = a_plus.matmul(&updated_inv).expect("prod");
    let err = prod
        .sub(&DenseMatrix::identity(3))
        .expect("diff")
        .frobenius_norm();
    assert!(err < 1e-12, "woodbury err = {err:e}");
}

#[test]
fn veb_bvh_matches_brute_force_identically_and_falls_back_below_16() {
    // < 16 bodies uses brute-force fallback
    let small: Vec<Aabb3> = (0..8)
        .map(|i| {
            let x = (i as f64) * 0.4;
            Aabb3::new([x, 0.0, 0.0], [x + 0.6, 1.0, 1.0])
        })
        .collect();
    let bvh_small = VebBvh::build(&small);
    assert!(bvh_small.uses_brute_force_fallback());
    assert_eq!(
        bvh_small.query_overlapping_pairs(),
        brute_force_pairs(&small)
    );

    // 40 bodies uses vEB layout and matches brute-force pairs identically
    let many: Vec<Aabb3> = (0..40)
        .map(|i| {
            let x = ((i * 7) % 13) as f64 * 0.5;
            let y = ((i * 5) % 11) as f64 * 0.5;
            let z = ((i * 3) % 7) as f64 * 0.5;
            Aabb3::new([x, y, z], [x + 0.75, y + 0.75, z + 0.75])
        })
        .collect();
    let bvh_many = VebBvh::build(&many);
    assert!(!bvh_many.uses_brute_force_fallback());
    assert!(bvh_many.node_count() >= many.len());
    assert_eq!(bvh_many.query_overlapping_pairs(), brute_force_pairs(&many));
}

#[test]
fn lorentz_socp_fails_closed_on_nonfinite_velocity_offdiagonal_delassus_and_tol() {
    let valid_delassus = [[0.5, 0.0, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, 0.5]];

    let nan_vel = ContactProblem {
        v_free: [f64::NAN, 0.0, 0.0],
        delassus: valid_delassus,
        mu: 0.5,
        restitution: 0.0,
    };
    assert!(matches!(
        solve_lorentz_socp(nan_vel, 50, 1e-9),
        Err(ContactSolverError::NonFiniteInput { field: "v_free" })
    ));

    let nan_offdiag = ContactProblem {
        v_free: [-1.0, 0.5, 0.0],
        delassus: [[0.5, f64::NAN, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, 0.5]],
        mu: 0.5,
        restitution: 0.0,
    };
    assert!(matches!(
        solve_lorentz_socp(nan_offdiag, 50, 1e-9),
        Err(ContactSolverError::NonFiniteInput { field: "delassus" })
    ));

    let valid_prob = ContactProblem {
        v_free: [-1.0, 0.5, 0.0],
        delassus: valid_delassus,
        mu: 0.5,
        restitution: 0.0,
    };
    assert!(matches!(
        solve_lorentz_socp(valid_prob, 50, f64::NAN),
        Err(ContactSolverError::NonFiniteInput { field: "tol" })
    ));
}
