#![forbid(unsafe_code)]

//! Owned integration tests for `frob-algebra` Reynolds symmetry projection & dense bypass (`RCB-07B`).

use std::io::{self, Write};

use frob_algebra::{
    DEFAULT_SYMMETRY_TOL, DenseMatrix, FiniteGroup, GroupAction, ReynoldsMode, SignedPermOp,
    equivariance_defect, reynolds_projectors, solve_dense, solve_isotypic_or_bypass,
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
