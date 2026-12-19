#![forbid(unsafe_code)]

//! Owned integration tests for `frob-algebra` Reynolds symmetry projection & dense bypass (`RCB-07B`).

use std::io::{self, Write};
use std::time::Instant;

use frob_algebra::{
    AlgebraError, BlockPolicy, DEFAULT_SYMMETRY_TOL, DenseMatrix, DenseReason, FiniteGroup,
    GroupAction, PreparedAction, PreparedDense, ReynoldsMode, SignedPermOp, equivariance_defect,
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

// A flagged polygon has two flags at each site, interchanged by
// reflection. Its flags form a free transitive Dn set (regular action).
fn polygon(n: usize, width: usize, flagged: bool) -> GroupAction {
    let flags = if flagged { 2 } else { 1 };
    let dim = n * width * flags;
    let mut ops = Vec::new();
    for reflect in [false, true] {
        for turn in 0..n {
            let mut perm = Vec::new();
            for site in 0..n {
                let dst = (turn + if reflect { n - site } else { site }) % n;
                for flag in 0..flags {
                    let other = if reflect { flags - 1 - flag } else { flag };
                    for channel in 0..width {
                        perm.push((dst * flags + other) * width + channel);
                    }
                }
            }
            ops.push(SignedPermOp::new(perm, vec![1; dim]).unwrap());
        }
    }
    GroupAction::new(FiniteGroup::Dn(n), dim, ops).unwrap()
}

fn signed_relabel(action: &GroupAction) -> GroupAction {
    let d = action.dim;
    let label = |i: usize| (d + 1 - i) % d;
    let sign = |i: usize| if i % 3 == 1 { -1 } else { 1 };
    let mut result = action.clone();
    for (old, new) in action.ops.iter().zip(&mut result.ops) {
        for (i, &j) in old.perm.iter().enumerate() {
            new.perm[label(i)] = label(j);
            new.signs[label(i)] = sign(i) * old.signs[i] * sign(j);
        }
    }
    result
}

fn relative(a: &DenseMatrix, b: &DenseMatrix) -> f64 {
    a.sub(b).unwrap().frobenius_norm() / b.frobenius_norm().max(1.0)
}

fn assert_resolution(action: &GroupAction) -> Vec<(String, usize)> {
    let ps = reynolds_projectors(action).unwrap();
    let mut sum = DenseMatrix::zeros(action.dim, action.dim);
    let mut modes = Vec::new();
    for (i, mode) in ps.iter().enumerate() {
        let p = &mode.projector;
        let q = &mode.basis;
        assert!(mode.subspace_dim > 0);
        assert_eq!(q.cols(), mode.subspace_dim);
        let trace = (0..action.dim).map(|i| p.get(i, i)).sum::<f64>();
        assert!((trace - mode.subspace_dim as f64).abs() < 1e-10);
        assert!(relative(&p.transpose(), p) < 1e-10);
        assert!(relative(&p.matmul(p).unwrap(), p) < 1e-10);
        assert!(relative(&q.matmul(&q.transpose()).unwrap(), p) < 1e-10);
        assert!(
            relative(
                &q.transpose().matmul(q).unwrap(),
                &DenseMatrix::identity(q.cols())
            ) < 1e-10
        );
        for prior in &ps[..i] {
            assert_ne!(mode.irrep_name, prior.irrep_name);
            assert!(p.matmul(&prior.projector).unwrap().frobenius_norm() < 1e-10);
        }
        for op in &action.ops {
            let r = op.try_to_matrix().unwrap();
            assert!(relative(&r.matmul(p).unwrap(), &p.matmul(&r).unwrap()) < 1e-10);
        }
        sum = sum.add(p).unwrap();
        modes.push((mode.irrep_name.clone(), mode.subspace_dim));
    }
    assert!(relative(&sum, &DenseMatrix::identity(action.dim)) < 1e-10);
    modes
}

#[test]
fn real_character_tables_and_regular_signed_repeated_resolutions() {
    for n in 2..=6 {
        let group = FiniteGroup::Dn(n);
        let rows: Vec<_> = group.real_characters().unwrap().collect();
        let linear = if n % 2 == 0 { 4 } else { 2 };
        assert_eq!(rows.len(), linear + (n - 1) / 2);
        assert_eq!(
            rows.iter().filter(|c| c.frequency.is_none()).count(),
            linear
        );
        assert_eq!(
            rows.iter().map(|c| c.values[0].powi(2)).sum::<f64>(),
            (2 * n) as f64
        );
        for (i, a) in rows.iter().enumerate() {
            assert_eq!(a.values.len(), 2 * n);
            for (j, b) in rows.iter().enumerate() {
                let dot: f64 = a.values.iter().zip(&b.values).map(|(x, y)| x * y).sum();
                let expected = if i == j { (2 * n) as f64 } else { 0.0 };
                assert!((dot - expected).abs() < 1e-10);
            }
        }
        for copies in [1, 2] {
            let action = polygon(n, copies, true);
            let expected: Vec<_> = rows
                .iter()
                .map(|c| (c.name.clone(), copies * c.values[0].powi(2) as usize))
                .collect();
            assert_eq!(assert_resolution(&action), expected);
            assert_eq!(assert_resolution(&signed_relabel(&action)), expected);
        }
    }
}

#[test]
fn quotient_actions_generator_relabeling_and_klein_order() {
    let klein = GroupAction::quadruped_d2(3).unwrap();
    let ops = [0, 3, 1, 2].map(|i| klein.ops[i].clone()).to_vec();
    let dn = GroupAction::new(FiniteGroup::Dn(2), 12, ops).unwrap();
    let historical = reynolds_projectors(&klein).unwrap();
    let mapped = reynolds_projectors(&dn).unwrap();
    // (++), (--), (+-), (-+) in the (lr,fb) sign convention.
    for (a, i) in mapped.iter().zip([0, 3, 1, 2]) {
        assert_eq!(a.projector, historical[i].projector);
    }
    assert_eq!(assert_resolution(&dn).len(), 4);
    let a = polygon(5, 1, true);
    let changed = (0..10)
        .map(|i| a.ops[5 * (i / 5) + (2 * i) % 5].clone())
        .collect();
    let relabeled = GroupAction::new(a.group, a.dim, changed).unwrap();
    assert_resolution(&relabeled);
    let p = reynolds_projectors(&a).unwrap();
    let q = reynolds_projectors(&relabeled).unwrap();
    assert!(relative(&p[2].projector, &q[3].projector) < 1e-10);

    let c2 = GroupAction::bilateral_c2(2).unwrap();
    let quotient = GroupAction::new(
        FiniteGroup::Dn(5),
        4,
        (0..10).map(|i| c2.ops[i / 5].clone()).collect(),
    )
    .unwrap();
    assert_eq!(
        assert_resolution(&quotient),
        [("trivial".into(), 2), ("det".into(), 2)]
    );
    let trivial = GroupAction::new(FiniteGroup::C2, 1, vec![SignedPermOp::identity(1); 2]).unwrap();
    assert_eq!(assert_resolution(&trivial), [("trivial(+)".into(), 1)]);
    assert_resolution(&GroupAction::bilateral_c2(0).unwrap());
}

fn reject(action: GroupAction) {
    let m = DenseMatrix::identity(action.dim.min(12));
    let b = vec![1.0; m.rows()];
    let cause = action.validate().unwrap_err();
    assert_eq!(
        GroupAction::new(action.group, action.dim, action.ops.clone()).unwrap_err(),
        cause
    );
    assert_eq!(equivariance_defect(&m, &action).unwrap_err(), cause);
    assert_eq!(reynolds_projectors(&action).unwrap_err(), cause);
    for tol in [DEFAULT_SYMMETRY_TOL, f64::NAN] {
        assert_eq!(
            solve_isotypic_or_bypass(&m, &b, &action, tol).unwrap_err(),
            cause
        );
    }
    writeln!(
        io::stdout().lock(),
        "group={:?} rejected={cause}",
        action.group
    )
    .unwrap();
}

#[test]
fn malformed_literals_and_overflow_are_rejected_before_indexing_or_bypass() {
    let base = polygon(5, 1, true);
    let mutate = |f: fn(&mut GroupAction)| {
        let mut a = base.clone();
        f(&mut a);
        reject(a);
    };
    mutate(|a| a.ops[2].signs[0] = -1);
    mutate(|a| a.ops[2].signs[0] = 0);
    mutate(|a| {
        a.ops[2].signs.pop();
    });
    mutate(|a| {
        a.ops[2].perm.pop();
    });
    mutate(|a| {
        a.ops.pop();
    });
    mutate(|a| a.ops[0].signs.fill(-1));
    mutate(|a| a.ops[1].perm[0] = a.ops[1].perm[1]);
    mutate(|a| a.ops[1].perm[0] = usize::MAX);
    mutate(|a| a.ops.swap(2, 3));
    mutate(|a| a.dim += 1);
    mutate(|a| a.dim = usize::MAX);
    mutate(|a| a.group = FiniteGroup::Dn(usize::MAX));
    // Rotation and reflection separately have the right orders but
    // commute here, contradicting s r s = r^-1.
    mutate(|a| {
        for j in 0..5 {
            a.ops[5 + j] = a.ops[j].clone();
        }
    });
    let mut klein = GroupAction::quadruped_d2(1).unwrap();
    klein.ops[3] = klein.ops[0].clone();
    reject(klein);
    let cycle = SignedPermOp::new(vec![1, 2, 0], vec![1; 3]).unwrap();
    reject(GroupAction {
        group: FiniteGroup::C2,
        dim: 3,
        ops: vec![SignedPermOp::identity(3), cycle],
    });
    for n in [0, 1, usize::MAX / 2, usize::MAX] {
        assert!(FiniteGroup::Dn(n).real_characters().is_err());
    }
    assert!(GroupAction::bilateral_c2(usize::MAX).is_err());
    assert!(GroupAction::quadruped_d2(usize::MAX / 4).is_err());
    assert!(GroupAction::quadruped_d2(usize::MAX).is_err());
    assert!(DenseMatrix::from_row_major(usize::MAX, 2, Vec::new()).is_err());
    assert!(
        SignedPermOp {
            perm: vec![1],
            signs: vec![1]
        }
        .try_to_matrix()
        .is_err()
    );
}

fn ring_fourier_projector(k: usize) -> DenseMatrix {
    // Independent real sampled Fourier basis, channel by channel.
    let mut p = DenseMatrix::zeros(18, 18);
    let count = if k == 0 || k == 3 { 1 } else { 2 };
    for axis in 0..count {
        let wave: Vec<_> = (0..6)
            .map(|i| {
                let theta = std::f64::consts::TAU * (k * i) as f64 / 6.0;
                if axis == 0 { theta.cos() } else { theta.sin() }
            })
            .collect();
        let norm2: f64 = wave.iter().map(|x| x * x).sum();
        for i in 0..18 {
            for j in (i % 3..18).step_by(3) {
                p.set(i, j, p.get(i, j) + wave[i / 3] * wave[j / 3] / norm2);
            }
        }
    }
    p
}

#[test]
fn six_site_three_channel_public_solver_resolves_fourier_modes() {
    let a = polygon(6, 3, false);
    assert_eq!(
        assert_resolution(&a),
        [
            ("trivial".into(), 3),
            ("alternating".into(), 3),
            ("plane-1".into(), 6),
            ("plane-2".into(), 6)
        ]
    );
    // Stable test-fixture checksum over the ordered signed images.
    let digest = a
        .ops
        .iter()
        .flat_map(|op| op.perm.iter().zip(&op.signs))
        .flat_map(|(&dst, &sign)| [dst as u8, sign as u8])
        .fold(0xcbf29ce484222325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
        });
    let mut m = DenseMatrix::zeros(18, 18);
    for (mode, k) in reynolds_projectors(&a).unwrap().iter().zip([0, 3, 1, 2]) {
        let expected = ring_fourier_projector(k);
        let error = relative(&mode.projector, &expected);
        writeln!(io::stdout().lock(),
            "group=D6 order=12 action_fnv64={digest:016x} mode={} rank={} projector_relative={error:e}",
            mode.irrep_name, mode.subspace_dim).unwrap();
        assert!(error < 1e-10);
        m = m.add(&expected.scale(1.0 + k as f64)).unwrap();
    }
    let b: Vec<_> = (0..18).map(|i| (i * i + 1) as f64).collect();
    let answer = solve_isotypic_or_bypass(&m, &b, &a, DEFAULT_SYMMETRY_TOL).unwrap();
    assert_eq!(answer.block_dims, [3, 3, 6, 6]);
    assert!(matches!(
        answer.mode,
        ReynoldsMode::IsotypicReduced { block_count: 4, .. }
    ));
    for (x, y) in answer.x.iter().zip(solve_dense(&m, &b).unwrap()) {
        assert!((x - y).abs() < 1e-10);
    }
}

fn square(n: usize, data: &[f64]) -> DenseMatrix {
    DenseMatrix::from_row_major(n, n, data.to_vec()).unwrap()
}

fn rel_vec(a: &[f64], b: &[f64]) -> f64 {
    assert_eq!(a.len(), b.len());
    let diff = a
        .iter()
        .zip(b)
        .map(|(x, y)| (x - y) * (x - y))
        .sum::<f64>()
        .sqrt();
    let norm = b.iter().map(|y| y * y).sum::<f64>().sqrt();
    if norm == 0.0 { diff } else { diff / norm }
}

#[test]
fn commutators_survive_overflowing_differences_and_underflowing_squares() {
    let swap = GroupAction::bilateral_c2(1).unwrap();
    let huge = square(2, &[1e308, 0.0, 0.0, -1e308]);
    assert!((equivariance_defect(&huge, &swap).unwrap() - 2.0).abs() < 1e-14);
    let tiny = square(2, &[1.0, 1e-200, 0.0, 1.0]);
    assert!((equivariance_defect(&tiny, &swap).unwrap() / 1e-200 - 1.0).abs() < 1e-14);
    let basis = PreparedAction::new(&swap).unwrap();
    let checked = basis
        .prepare(&tiny, 0.0)
        .unwrap()
        .solve(&[0.0, 1.0])
        .unwrap();
    assert_eq!(checked.fallback, Some(DenseReason::Commutator));
    assert_eq!(checked.solution.x, [-1e-200, 1.0]);
}

#[test]
fn tiny_scale_hidden_rhs_and_near_singularity_require_independent_checks() {
    let group = GroupAction::bilateral_c2(1).unwrap();
    let basis = PreparedAction::new(&group).unwrap();
    let small = square(2, &[1e-12, 0.0, 0.0, 2e-12]);
    let rhs = [1e-12, 2e-12];
    assert!(equivariance_defect(&small, &group).unwrap() < DEFAULT_SYMMETRY_TOL);
    let wrong = small.matvec(&[2.0 / 3.0, 4.0 / 3.0]).unwrap();
    assert!(rel_vec(&wrong, &rhs) > 0.3);
    let prepared = basis.prepare(&small, DEFAULT_SYMMETRY_TOL).unwrap();
    let answer = prepared.solve(&rhs).unwrap();
    assert_eq!(answer.fallback, Some(DenseReason::Reconstruction));
    assert_eq!(answer.solution.x, [1.0, 1.0]);
    assert_eq!(answer.backward_error, 0.0);
    assert_eq!(prepared.factor_dims(), [2]);
    assert_eq!(
        solve_isotypic_or_bypass(&small, &rhs, &group, DEFAULT_SYMMETRY_TOL).unwrap(),
        answer.solution
    );

    // This perturbation takes the odd coordinate into the even coordinate.
    // It vanishes on an even RHS and is below the matrix admission bound.
    let e = 3.0e-11;
    let almost = square(2, &[1.0 + e, -e, e, 1.0 - e]);
    let two = basis.prepare(&almost, 1e-8).unwrap();
    let even = two.solve(&[1.0, 1.0]).unwrap();
    assert_eq!(even.fallback, None);
    assert_eq!(two.factor_dims(), [1, 1]);
    let odd = two.solve(&[1.0, -1.0]).unwrap();
    assert_eq!(odd.fallback, Some(DenseReason::Residual));
    assert!(
        rel_vec(
            &odd.solution.x,
            &solve_dense(&almost, &[1.0, -1.0]).unwrap()
        ) < 1e-14
    );
    assert_eq!(two.factor_dims(), [1, 1, 2]);
    assert_eq!(two.solve(&[1.0, -1.0]).unwrap(), odd);
    assert_eq!(two.solve(&[1.0, 1.0]).unwrap(), even);
    assert_eq!(two.factor_dims(), [1, 1, 2]);
    let near = square(2, &[1.0, 1.0 - 1e-12, 1.0 - 1e-12, 1.0]);
    let near_answer = basis
        .prepare(&near, DEFAULT_SYMMETRY_TOL)
        .unwrap()
        .solve(&[1.0, -1.0])
        .unwrap();
    assert_eq!(near_answer.fallback, Some(DenseReason::Conditioning));
    assert!(near_answer.backward_error < 1e-11);
    let singular = square(2, &[1.0, 1.0, 1.0, 1.0]);
    assert!(matches!(
        basis.prepare(&singular, DEFAULT_SYMMETRY_TOL),
        Err(AlgebraError::SingularMatrix { .. })
    ));
}

#[test]
fn prepared_factors_bind_matrix_action_and_reference_policy() {
    let a = GroupAction::bilateral_c2(1).unwrap();
    let basis = PreparedAction::new(&a).unwrap();
    let first = DenseMatrix::identity(2);
    let second = first.scale(2.0);
    let old = basis.prepare(&first, DEFAULT_SYMMETRY_TOL).unwrap();
    let new = basis.prepare(&second, DEFAULT_SYMMETRY_TOL).unwrap();
    assert!(rel_vec(&old.solve(&[3.0, -4.0]).unwrap().solution.x, &[3.0, -4.0]) < 1e-14);
    assert!(rel_vec(&new.solve(&[3.0, -4.0]).unwrap().solution.x, &[1.5, -2.0]) < 1e-14);
    assert_eq!(old.solve(&[0.0, 0.0]).unwrap().backward_error, 0.0);
    for tol in [-1.0, f64::NAN, f64::INFINITY] {
        let dense = basis.prepare(&first, tol).unwrap();
        assert_eq!(
            dense.solve(&[1.0, 0.0]).unwrap().fallback,
            Some(DenseReason::InvalidTolerance)
        );
    }
    let reference = basis
        .prepare_with_policy(&first, DEFAULT_SYMMETRY_TOL, BlockPolicy::ReferenceOnly)
        .unwrap();
    assert_eq!(reference.factor_dims(), [2]);
    assert_eq!(
        reference.solve(&[2.0, -2.0]).unwrap().fallback,
        Some(DenseReason::ReferenceOnly)
    );
    let mut corrupted = a.clone();
    corrupted.ops[1].signs[0] = -1;
    assert!(PreparedAction::new(&corrupted).is_err());
    let bad = [f64::INFINITY, f64::NEG_INFINITY, f64::NAN];
    for invalid in bad {
        assert!(
            basis
                .prepare(&square(2, &[1.0, invalid, 0.0, 1.0]), DEFAULT_SYMMETRY_TOL)
                .is_err()
        );
        assert!(old.solve(&[invalid, 0.0]).is_err());
    }
    let huge = f64::MAX;
    assert!(
        basis
            .prepare(&first.scale(huge), DEFAULT_SYMMETRY_TOL)
            .is_err()
    );
    assert!(old.solve(&[huge, huge]).is_err());
    assert!(PreparedDense::new(&square(2, &[huge, huge, huge, -huge])).is_err());
    assert!(old.solve(&[1.0]).is_err());
    assert!(
        basis
            .prepare(&DenseMatrix::zeros(2, 3), DEFAULT_SYMMETRY_TOL)
            .is_err()
    );
    let empty = GroupAction::bilateral_c2(0).unwrap();
    let zero = DenseMatrix::zeros(0, 0);
    let empty_basis = PreparedAction::new(&empty).unwrap();
    let no_modes = empty_basis.prepare(&zero, 0.0).unwrap();
    assert!(no_modes.factor_dims().is_empty());
    assert!(no_modes.solve(&[]).unwrap().solution.x.is_empty());
}

#[test]
fn signed_repeated_planes_and_quotients_preserve_nonsymmetric_pivots() {
    let pivot = square(3, &[0., 1., 2., 0., 2., 1., 4., 3., -1.]);
    let cached = PreparedDense::new(&pivot).unwrap();
    for b in [[2., -1., 0.], [-5., 1., 3.]] {
        let x = cached.solve(&b).unwrap();
        assert!(rel_vec(&pivot.matvec(&x).unwrap(), &b) < 1e-14);
    }
    for a in [
        polygon(3, 1, false),
        signed_relabel(&polygon(5, 2, true)),
        signed_relabel(&polygon(6, 3, false)),
        GroupAction::quadruped_d2(2).unwrap(),
    ] {
        // Average a nonsymmetric, diagonally dominant operator by literal
        // conjugation. This covers signed actions with no preferred ordering.
        let d = a.dim;
        let mut raw = DenseMatrix::identity(d).scale(3.0);
        for i in 0..d {
            raw.set(i, (i + 1) % d, 0.7);
            raw.set((i + 2) % d, i, 0.01 * (i + 1) as f64);
        }
        let mut m = DenseMatrix::zeros(d, d);
        for op in &a.ops {
            let q = op.to_matrix();
            m = m
                .add(&q.matmul(&raw).unwrap().matmul(&q.transpose()).unwrap())
                .unwrap();
        }
        let m = m.scale(1.0 / a.ops.len() as f64);
        let b: Vec<_> = (0..d)
            .map(|i| if i % 3 == 1 { -(i as f64) } else { 1.0 })
            .collect();
        let basis = PreparedAction::new(&a).unwrap();
        let solve = basis.prepare(&m, DEFAULT_SYMMETRY_TOL).unwrap();
        let result = solve.solve(&b).unwrap();
        assert_eq!(result.fallback, None);
        assert!(rel_vec(&result.solution.x, &solve_dense(&m, &b).unwrap()) < 1e-11);
        if d == 3 {
            assert_eq!(solve.factor_dims(), [1, 1]);
        }
        if d == 18 {
            assert_eq!(solve.factor_dims(), [3, 3, 3, 3]);
        }
        if d == 20 {
            assert_eq!(solve.factor_dims(), [2, 2, 4, 4]);
        }
    }
}

fn sample_signed(seed: &mut u64) -> f64 {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    ((*seed >> 11) as f64) * (2.0 / (1_u64 << 53) as f64) - 1.0
}

fn periodic_ring(seed: &mut u64) -> DenseMatrix {
    // I x A + sum_j (2I - R^j - R^-j) x B_j. The two antipodal
    // neighbors at j=3 coincide, so that contribution is counted twice.
    let mut m = DenseMatrix::zeros(18, 18);
    for jump in 0..=3 {
        let raw = square(3, &std::array::from_fn::<_, 9, _>(|_| sample_signed(seed)));
        let block = raw
            .transpose()
            .matmul(&raw)
            .unwrap()
            .add(&DenseMatrix::identity(3).scale(1.0 + jump as f64 * 0.1))
            .unwrap();
        for i in 0..18 {
            for j in 0..18 {
                let site = i / 3;
                let other = j / 3;
                let weight = if jump == 0 {
                    i32::from(site == other)
                } else {
                    2 * i32::from(site == other)
                        - i32::from((site + jump) % 6 == other)
                        - i32::from((other + jump) % 6 == site)
                };
                m.set(
                    i,
                    j,
                    m.get(i, j) + f64::from(weight) * block.get(i % 3, j % 3),
                );
            }
        }
    }
    m
}

// Linux worker thread CPU, excluding unrelated tests. Keep wall time
// separate, and report absence on platforms without this clock.
fn thread_cpu_ns() -> Option<u64> {
    std::fs::read_to_string("/proc/thread-self/schedstat")
        .ok()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn measured<T>(label: &str, run: impl FnOnce() -> T) -> T {
    let cpu = thread_cpu_ns();
    let start = Instant::now();
    let value = run();
    let wall = start.elapsed().as_nanos();
    let cpu = cpu.zip(thread_cpu_ns()).and_then(|(a, b)| b.checked_sub(a));
    writeln!(
        io::stdout().lock(),
        "group=D6 stage={label} wall_ns={wall} thread_cpu_ns={cpu:?}"
    )
    .unwrap();
    value
}

#[test]
fn periodic_ring_reuses_four_factors_for_one_thousand_independent_rhs() {
    const SEED: u64 = 0xd603_2026;
    let mut seed = SEED;
    let m = periodic_ring(&mut seed);
    let action = polygon(6, 3, false);
    let inputs: Vec<[f64; 18]> = (0..1000)
        .map(|_| std::array::from_fn(|_| sample_signed(&mut seed)))
        .collect();
    assert!(inputs.iter().all(|b| b[0] != b[3] && b[3] != b[15]));
    let basis = PreparedAction::new(&action).unwrap();
    let prepared = measured("schur_basis_and_factors", || {
        basis.prepare(&m, DEFAULT_SYMMETRY_TOL).unwrap()
    });
    assert_eq!(prepared.factor_dims(), [3, 3, 3, 3]);
    let dense = measured("dense_factor", || PreparedDense::new(&m).unwrap());
    let cold: Vec<_> = measured("cold_gaussian", || {
        inputs.iter().map(|b| solve_dense(&m, b).unwrap()).collect()
    });
    let cached: Vec<_> = measured("cached_dense_apply_and_check", || {
        inputs.iter().map(|b| dense.solve(b).unwrap()).collect()
    });
    let reduced: Vec<_> = measured("schur_apply_and_check", || {
        inputs.iter().map(|b| prepared.solve(b).unwrap()).collect()
    });
    let mut max_error = 0.0_f64;
    let mut max_residual = 0.0_f64;
    let mut max_backward = 0.0_f64;
    let mut hits = 0;
    for (((b, x), y), z) in inputs.iter().zip(&cold).zip(&cached).zip(&reduced) {
        assert!(matches!(
            z.solution.mode,
            ReynoldsMode::IsotypicReduced { block_count: 4, .. }
        ));
        assert_eq!(z.solution.block_dims, [3, 3, 6, 6]);
        assert_eq!(z.fallback, None);
        assert!(rel_vec(y, x) < 1e-10);
        let error = rel_vec(&z.solution.x, x);
        let residual = rel_vec(&m.matvec(&z.solution.x).unwrap(), b);
        assert!(error <= 1e-10 && residual <= 1e-10 && z.backward_error <= 1e-11);
        max_error = max_error.max(error);
        max_residual = max_residual.max(residual);
        max_backward = max_backward.max(z.backward_error);
        hits += 1;
    }
    assert_eq!(hits, 1000);
    let dims = prepared.factor_dims();
    assert_eq!(dims, [3, 3, 3, 3]);
    let mut loaded = m.clone();
    for i in 0..3 {
        loaded.set(i, i, loaded.get(i, i) + 10.0);
    }
    let changed = basis.prepare(&loaded, DEFAULT_SYMMETRY_TOL).unwrap();
    let control = changed.solve(&inputs[0]).unwrap();
    assert_eq!(control.fallback, Some(DenseReason::Commutator));
    assert_eq!(changed.factor_dims(), [18]);
    assert!(
        rel_vec(
            &control.solution.x,
            &solve_dense(&loaded, &inputs[0]).unwrap()
        ) < 1e-11
    );
    assert!(rel_vec(&loaded.matvec(&reduced[0].solution.x).unwrap(), &inputs[0]) > 1e-4);
    writeln!(io::stdout().lock(),
        "group=D6 seed={SEED} order=12 ranks={:?} factors={dims:?} factor_count={} rhs={} prepared_hits={hits} delta={:e} max_residual={max_residual:e} max_error={max_error:e} max_backward={max_backward:e} changed_delta={:e} changed_fallback={:?}",
        reduced[0].solution.block_dims,dims.len(),inputs.len(),equivariance_defect(&m,&action).unwrap(),
        equivariance_defect(&loaded,&action).unwrap(),control.fallback).unwrap();
}
