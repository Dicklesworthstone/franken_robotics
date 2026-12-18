#![forbid(unsafe_code)]

//! Owned integration tests for `frob-algebra` Reynolds symmetry projection & dense bypass (`RCB-07B`).

use frob_algebra::{
    DEFAULT_SYMMETRY_TOL, DenseMatrix, GroupAction, ReynoldsMode, equivariance_defect,
    reynolds_projectors, solve_dense, solve_isotypic_or_bypass,
};

#[test]
fn d2_quadruped_reynolds_matches_dense_to_1e12_and_bypasses_asymmetry() {
    // 12-DoF quadruped mass-like SPD matrix equivariant under D_2 (4 identical 3-DoF legs with symmetric coupling)
    let action = GroupAction::quadruped_d2(3).expect("D_2 action");
    let n = 12;
    let mut m = DenseMatrix::zeros(n, n);
    for leg in 0..4 {
        let base = leg * 3;
        // Identical 3x3 SPD leg block
        m.set(base, base, 5.0);
        m.set(base + 1, base + 1, 4.2);
        m.set(base + 2, base + 2, 3.1);
        m.set(base, base + 1, 0.35);
        m.set(base + 1, base, 0.35);
        m.set(base + 1, base + 2, -0.2);
        m.set(base + 2, base + 1, -0.2);
        // Equivariant cross-leg coupling (symmetric across LR/FB pairs)
        for other in 0..4 {
            if other != leg {
                m.set(base, other * 3, 0.15);
            }
        }
    }

    // Projectors partition identity into 4 blocks of dim 3 (4x reduction per block!)
    let projs = reynolds_projectors(&action).expect("projectors");
    assert_eq!(projs.len(), 4);
    let mut sum_p = DenseMatrix::zeros(n, n);
    for p in &projs {
        assert_eq!(p.subspace_dim, 3);
        let p2 = p.projector.matmul(&p.projector).expect("P^2");
        assert!(p2.sub(&p.projector).expect("diff").frobenius_norm() < 1e-12);
        sum_p = sum_p.add(&p.projector).expect("sum");
    }
    assert!(
        sum_p
            .sub(&DenseMatrix::identity(n))
            .expect("sum - I")
            .frobenius_norm()
            < 1e-12
    );

    let b: Vec<f64> = (0..n)
        .map(|i| 1.0 + 0.37 * (i as f64) - 0.05 * ((i * i) as f64))
        .collect();
    let x_dense = solve_dense(&m, &b).expect("dense solve");
    let iso = solve_isotypic_or_bypass(&m, &b, &action, DEFAULT_SYMMETRY_TOL).expect("iso solve");
    assert!(matches!(
        iso.mode,
        ReynoldsMode::IsotypicReduced { block_count: 4, .. }
    ));
    assert_eq!(iso.block_dims, vec![3, 3, 3, 3]);
    let max_err = x_dense
        .iter()
        .zip(iso.x.iter())
        .map(|(&a, &b)| (a - b).abs())
        .fold(0.0_f64, f64::max);
    assert!(max_err < 1e-12, "max_err = {max_err:e}");

    // Negative control: asymmetric +0.05 kg perturbation on leg 0 breaks D_2 symmetry
    let mut m_asym = m.clone();
    m_asym.set(0, 0, m_asym.get(0, 0) + 0.05);
    let defect = equivariance_defect(&m_asym, &action).expect("defect");
    assert!(defect > DEFAULT_SYMMETRY_TOL);
    let bypassed =
        solve_isotypic_or_bypass(&m_asym, &b, &action, DEFAULT_SYMMETRY_TOL).expect("bypass solve");
    assert!(matches!(bypassed.mode, ReynoldsMode::DenseBypass { .. }));
    let x_asym_dense = solve_dense(&m_asym, &b).expect("dense asym");
    let asym_err = x_asym_dense
        .iter()
        .zip(bypassed.x.iter())
        .map(|(&a, &b)| (a - b).abs())
        .fold(0.0_f64, f64::max);
    assert!(asym_err < 1e-12);
}

#[test]
fn reynolds_and_dense_solver_reject_nan_inputs_and_nan_tolerance_bypass() {
    use frob_algebra::AlgebraError;

    let action = GroupAction::bilateral_c2(1).expect("C2 action");

    // Non-finite matrix must report NaN equivariance defect (never 0.0) and fail solve.
    let mut m_nan = DenseMatrix::identity(2);
    m_nan.set(0, 1, f64::NAN);
    let defect = equivariance_defect(&m_nan, &action).expect("defect shape ok");
    assert!(defect.is_nan(), "expected NaN defect, got {defect}");
    assert!(matches!(
        solve_dense(&m_nan, &[1.0, 1.0]),
        Err(AlgebraError::SingularMatrix { .. })
    ));
    assert!(matches!(
        solve_isotypic_or_bypass(&m_nan, &[1.0, 1.0], &action, DEFAULT_SYMMETRY_TOL),
        Err(AlgebraError::SingularMatrix { .. })
    ));

    // Non-finite RHS must fail closed in solve_dense.
    let eye = DenseMatrix::identity(2);
    assert!(matches!(
        solve_dense(&eye, &[1.0, f64::NAN]),
        Err(AlgebraError::SingularMatrix { .. })
    ));

    // NaN or negative tolerance must bypass to dense rather than failing open into IsotypicReduced.
    let mut m_asym = DenseMatrix::identity(2);
    m_asym.set(0, 0, 2.0);
    let bypassed = solve_isotypic_or_bypass(&m_asym, &[2.0, 3.0], &action, f64::NAN)
        .expect("NaN tol must take exact dense bypass");
    assert!(matches!(bypassed.mode, ReynoldsMode::DenseBypass { .. }));
    assert!((bypassed.x[0] - 1.0).abs() < 1e-12);
    assert!((bypassed.x[1] - 3.0).abs() < 1e-12);

    // Non-square column mismatch must report observed column count, not row count.
    let rect = DenseMatrix::zeros(2, 3);
    assert_eq!(
        equivariance_defect(&rect, &action),
        Err(AlgebraError::DimensionMismatch {
            expected: 2,
            observed: 3,
        })
    );

    // Zero-dimensional action must still check b.len().
    let empty_action = GroupAction::bilateral_c2(0).expect("dim-0 C2");
    let empty_m = DenseMatrix::zeros(0, 0);
    assert_eq!(
        solve_isotypic_or_bypass(&empty_m, &[1.0], &empty_action, DEFAULT_SYMMETRY_TOL),
        Err(AlgebraError::DimensionMismatch {
            expected: 0,
            observed: 1,
        })
    );
}
