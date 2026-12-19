#![forbid(unsafe_code)]
#![cfg(feature = "testkit")]
//! N13-08. The same generator and host composition feed the controls and
//! the measured laws. In particular neither SO(3) nor SE(3) is reimplemented.

use frob_core::id::{Blake3, BlobHasher};
use frob_lie::testkit::*;
use frob_lie::{GaError, LieError, LieGroup, Quat, Se3, So3, Vec3};
use std::io::{self, Write};
use std::sync::OnceLock;

fn spec(group: Group) -> LawSpec {
    LawSpec::new(LawId::GroupAxioms, group, Scalar::F64)
}

fn quat(q: Quat) -> [f64; 4] {
    [q.w, q.x, q.y, q.z]
}
fn xyz(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}
fn rotation(a: So3, b: So3) -> Residual {
    let left = quat(*a.as_quat());
    let mut right = quat(*b.as_quat());
    if left.iter().zip(right).map(|(x, y)| x * y).sum::<f64>() < 0. {
        right = right.map(|v| -v);
    }
    Residual::components(left, right, 1.)
}

fn associativity(c: Case, swap: bool) -> Result<Residual, LieError> {
    let (g, h, k) = (c.se3(0)?, c.se3(1)?, c.se3(2)?);
    let compose = c.ops.compose;
    let lhs = compose(compose(g, h)?, k)?;
    let inner = if swap { compose(k, h)? } else { compose(h, k)? };
    let rhs = compose(g, inner)?;
    Ok(
        rotation(lhs.rotation(), rhs.rotation()).worst(Residual::vector(
            xyz(lhs.translation()),
            xyz(rhs.translation()),
        )),
    )
}

/// Every native invocation leaves a transport record, including the
/// first failing case, before asserting the result. The driver attaches
/// its source revision and pinned toolchain when collecting the output.
fn emit(group: Group, body: impl Fn(Case) -> Result<Residual, LieError> + Sync) {
    let configured = LawSpec {
        threads: 8,
        ..spec(group)
    }
    .configured()
    .unwrap();
    let report = run_law(configured, body).unwrap();
    let line = report
        .line(
            option_env!("FROB_GIT_REV").unwrap_or("unlabelled"),
            option_env!("RUSTUP_TOOLCHAIN").unwrap_or("unlabelled"),
        )
        .unwrap();
    writeln!(io::stdout().lock(), "marrow_law {line}").unwrap();
    assert!(report.passed(), "{line}");
}

#[test]
fn law_se3() {
    emit(Group::Se3, |c| associativity(c, false));
}

#[test]
fn law_so3() {
    emit(Group::So3, |c| {
        let (g, h, k) = (c.so3(0)?, c.so3(1)?, c.so3(2)?);
        Ok(rotation(
            g.compose(h)?.compose(k)?,
            g.compose(h.compose(k)?)?,
        ))
    });
}

#[test]
fn law_so2() {
    emit(Group::So2, |c| {
        let (g, h, k) = (c.so2(0)?, c.so2(1)?, c.so2(2)?);
        let left = g.compose(h)?.compose(k)?;
        let right = g.compose(h.compose(k)?)?;
        let mut r = Residual::components([left.cos(), left.sin()], [right.cos(), right.sin()], 1.);
        if left.turns() != right.turns() {
            r = Residual::scalar(left.total_angle_rad(), right.total_angle_rad(), 1.);
        }
        Ok(r)
    });
}

#[test]
fn ulp_dist_known_values() {
    assert_eq!(ulp_dist(1., 1. + f64::EPSILON, 1.), 1.);
    assert_eq!(ulp_dist(1f32, 1. + f32::EPSILON, 1.), 1.);
    let tiny = f64::from_bits(1);
    assert_eq!(ulp_dist(0., tiny, 1.), f64::MIN_POSITIVE);
    assert_eq!(ulp_dist(0., tiny, 0.), 1.);
    assert_eq!(ulp_dist(0f32, f32::from_bits(1), 0.), 1.);
    let v = Residual::vector([0., 2_f64.powi(20)], [2_f64.powi(-32), 2_f64.powi(20)]);
    assert_eq!(v.ulp, 1.);
    assert_eq!(v.component, 0);
    assert_eq!(Residual::single(1., 1. + f64::EPSILON, 1.).ulp, 0.);
    assert_eq!(
        ulp_dist(f64::MAX, f64::from_bits(f64::MAX.to_bits() - 1), 0.),
        1.
    );
    assert!(ulp_dist(f64::MAX, -f64::MAX, 1.).is_finite());
    for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(!ulp_dist(invalid, 0., 0.).is_finite());
        assert!(!ulp_dist(0., invalid, 0.).is_finite());
    }
}

#[test]
fn boundary_set_complete() {
    use Boundary::*;
    let mut expected = vec![
        Identity,
        HalfTurn(0),
        HalfTurn(1),
        HalfTurn(2),
        DiagonalHalfTurn,
        Small(26),
        Small(40),
        Small(52),
        ZeroAngle,
        LargeTranslation,
        ZeroTranslation,
        RawSign(false),
        RawSign(true),
    ];
    for i in 0..3 {
        expected.extend([ZeroTie(i, false), ZeroTie(i, true)]);
    }
    expected.push(NegativeZero);
    for k in [4, 10, 20, 30] {
        expected.extend([NearPi(k, false), NearPi(k, true)]);
    }
    assert_eq!(expected.len(), 28);
    assert_eq!(boundaries(Group::So3).collect::<Vec<_>>(), expected);
    expected.extend([Translation33, FullTurn33]);
    assert_eq!(boundaries(Group::Se3).collect::<Vec<_>>(), expected);
    assert_eq!(boundaries(Group::So2).count(), 11);
    for (b, sign) in [
        (PlanarCut, 0.),
        (PlanarBefore, f64::from_bits(1)),
        (PlanarAfter, -f64::from_bits(1)),
    ] {
        let z = boundary(Group::So2, b).so2(0).unwrap();
        assert_eq!(z.cos(), -1.);
        assert_eq!(z.sin().to_bits(), sign.to_bits());
    }
    for k in [4, 10, 20, 30] {
        let before = boundary(Group::So3, NearPi(k, false)).raw_quat(0);
        let after = boundary(Group::So3, NearPi(k, true)).raw_quat(0);
        assert!(before.w > 0. && after.w < 0.);
    }
    assert_eq!(
        boundary(Group::Se3, LargeTranslation).translation(0).norm(),
        1e6
    );
    for (i, law) in LawId::ALL.iter().enumerate() {
        assert_eq!(law.known_answer(), 239 + i as u16);
        assert!(!law.owner().is_empty());
    }
}

fn boundary(group: Group, b: Boundary) -> Case {
    let i = boundaries(group).position(|x| x == b).unwrap();
    Case::at(spec(group), i as u32)
}

#[test]
fn boundary_raw_sign_pairs() {
    use Boundary::*;
    for (b, neg) in [
        (RawSign(false), RawSign(true)),
        (ZeroTie(0, false), ZeroTie(0, true)),
        (ZeroTie(1, false), ZeroTie(1, true)),
        (ZeroTie(2, false), ZeroTie(2, true)),
    ] {
        let left = boundary(Group::So3, b);
        let right = boundary(Group::So3, neg);
        let q = quat(left.raw_quat(0));
        let minus = quat(right.raw_quat(0));
        assert_eq!(q, minus.map(|x| -x));
        assert_ne!(q.map(f64::to_bits), minus.map(f64::to_bits));
        let a = left.so3(0).unwrap();
        let b = right.so3(0).unwrap();
        assert_eq!(
            quat(*a.as_quat()).map(f64::to_bits),
            quat(*b.as_quat()).map(f64::to_bits)
        );
    }
    let c = boundary(Group::So3, NegativeZero);
    assert_eq!(c.raw_quat(0).x.to_bits(), (-0f64).to_bits());
    assert_eq!(c.so3(0).unwrap().as_quat().x.to_bits(), 0);
}

fn fingerprint(threads: u8) -> Blake3 {
    let law = LawSpec {
        cases: 10_000,
        threads,
        seed: 0x4925e451,
        ..spec(Group::Se3)
    };
    let digests: Vec<OnceLock<Blake3>> = (0..law.cases).map(|_| OnceLock::new()).collect();
    let report = run_law(law, |c| {
        let mut row = BlobHasher::new();
        for i in 0..3 {
            let theta = c.twist(i)?;
            let q = quat(c.raw_quat(i));
            let v = c.translation(i);
            if c.boundary.is_none() {
                assert!((1e-6..=1e6).contains(&v.norm()));
                assert!((2f64.powi(-40)..std::f64::consts::PI).contains(&theta.angular.norm()));
            }
            for value in q
                .into_iter()
                .chain(xyz(v))
                .chain(theta.to_array())
                .chain(c.dual(i).to_array())
            {
                row.update(&value.to_bits().to_le_bytes());
            }
        }
        digests[c.index as usize].set(row.finalize()).unwrap();
        let q = c.so3(0)?;
        Ok(rotation(q.compose(So3::identity())?, q))
    })
    .unwrap();
    assert!(report.passed());
    let mut all = BlobHasher::new();
    for row in digests {
        all.update(row.get().unwrap().as_bytes());
    }
    all.finalize()
}

#[test]
fn generator_reproducible() {
    let one = fingerprint(1);
    assert_eq!(one, fingerprint(8));
    writeln!(io::stdout().lock(), "marrow_inputs {}", one.to_hex()).unwrap();
    let c = Case::at(spec(Group::Se3), 103);
    let other = Case {
        law: LawId::Adjoint,
        ..c
    };
    assert_ne!(c.raw_quat(0), other.raw_quat(0));
    assert_ne!(c.raw_quat(0), c.raw_quat(1));
}

#[test]
fn runner_reports_first_failure() {
    let s = LawSpec {
        cases: 512,
        threads: 8,
        ..spec(Group::Se3)
    };
    let report = run_law(s, |c| associativity(c, true)).unwrap();
    let (i, Failure::Discrepancy(r)) = report.first_failure.unwrap() else {
        panic!("wrong failure")
    };
    assert!(i < report.boundary);
    assert_eq!(r, associativity(Case::at(s, i), true).unwrap());
    assert!(r.ulp > f64::from(s.tol_ulp));
    assert_eq!(report.cases, s.cases);
    let line = report.line("a46e31", "nightly").unwrap();
    for expected in [
        format!(r#""index":{i}"#),
        format!(r#""left":"{:016x}""#, r.left),
        format!(r#""right":"{:016x}""#, r.right),
        String::from(r#""inputs":[[""#),
    ] {
        assert!(line.contains(&expected));
    }
    let serial = run_law(LawSpec { threads: 1, ..s }, |c| associativity(c, true)).unwrap();
    assert!(line.contains(r#""thread_limit":8,"#));
    assert!(
        serial
            .line("a46e31", "nightly")
            .unwrap()
            .contains(r#""thread_limit":1,"#)
    );
    assert_eq!(report.worst, serial.worst);
    assert_eq!(report.first_failure, serial.first_failure);
}

#[test]
fn partial_runs_are_labelled() {
    let s = spec(Group::Se3)
        .configured_with(|key| (key == "MARROW_LAW_CASES").then(|| "1000".into()))
        .unwrap();
    let report = run_law(s, |c| associativity(c, false)).unwrap();
    assert!(report.passed());
    assert_eq!(report.cases, 1000);
    let line = report.line("a46e31", "nightly").unwrap();
    assert!(line.contains(r#""partial":true"#) && line.contains(r#""cases":1000"#));
    assert!(report.line("bad\nrevision", "nightly").is_err());
    let raised = s
        .configured_with(|key| (key == "MARROW_LAW_CASES").then(|| "4000".into()))
        .unwrap();
    assert_eq!(raised.cases, s.cases);
    assert!(s.configured_with(|_| Some("typo".into())).is_err());
}

#[test]
fn mutation_hook_swaps_one_op() {
    let original = Ops::default();
    let c = Case::at(spec(Group::Se3), 99);
    let x = c.twist(0).unwrap();
    let y = c.twist(1).unwrap();
    let f = c.dual(2);
    let (a, b) = (c.se3(0).unwrap(), c.se3(1).unwrap());
    let mirror = frob_lie::Isometry::from_signed_axes([[1, 0, 0], [0, -1, 0], [0, 0, 1]]).unwrap();
    for (index, id) in [
        MutationId::ReverseComposition,
        MutationId::ReversedCoadjoint,
        MutationId::SwappedBracket,
        MutationId::Se2AdSign,
        MutationId::CurvatureSign,
        MutationId::InverseCoadjoint,
        MutationId::PullbackAtUseSite,
        MutationId::PolarAxis,
        MutationId::LinearFirst,
    ]
    .into_iter()
    .enumerate()
    {
        with_mutation(id, |ops| {
            let changed = [
                (ops.compose)(a, b) != (original.compose)(a, b),
                (ops.coad)(x, f) != (original.coad)(x, f),
                (ops.bracket)(x, y) != (original.bracket)(x, y),
                (ops.se2_column)([2., 3.]) != (original.se2_column)([2., 3.]),
                (ops.curvature_bracket)(1) != (original.curvature_bracket)(1),
                (ops.coadjoint)(a, f) != (original.coadjoint)(a, f),
                (ops.move_load)(a, f).unwrap() != (original.move_load)(a, f).unwrap(),
                (ops.axis)(mirror, x.angular) != (original.axis)(mirror, x.angular),
                (ops.twist)(x.angular, x.linear) != (original.twist)(x.angular, x.linear),
            ];
            assert_eq!(changed, std::array::from_fn(|i| i == index));
            assert_eq!(ops.mutation(), Some(id));
        });
    }
    with_mutation(MutationId::ReversedCoadjoint, |ops| {
        let s = LawSpec {
            id: LawId::CoadjointPair,
            ops,
            cases: 32,
            ..spec(Group::Se3)
        };
        let report = run_law(s, |case| {
            let v = case.twist(1)?;
            let load = case.dual(1);
            Ok(Residual::vector(
                (case.ops.coad)(v, load).to_array(),
                (original.coad)(v, load).to_array(),
            ))
        })
        .unwrap();
        assert!(!report.passed());
        assert!(
            report
                .line("a46e31", "nightly")
                .unwrap()
                .contains(r#""mutation":"ReversedCoadjoint""#)
        );
    });
    assert_eq!(Ops::default().mutation(), None);
}

#[test]
fn expected_refusals_accounted() {
    let s = LawSpec {
        id: LawId::Jacobians,
        cases: 30,
        ..spec(Group::Se3)
    };
    let evaluate = |c: Case| -> Result<Residual, LieError> {
        let twist = c.twist(0)?;
        let inverse = Se3::left_jacobian_inverse(twist)?;
        // ad_x x vanishes, so J(x)^(-1) x = x.
        Ok(Residual::vector(
            inverse.apply(twist).to_array(),
            twist.to_array(),
        ))
    };
    let pure = boundary(Group::Se3, Boundary::Translation33)
        .twist(0)
        .unwrap();
    let left = Se3::left_jacobian(pure).unwrap();
    assert_eq!(left.matrix.m[4 * 6 + 2], -16.5);
    assert_eq!(left.matrix.m[5 * 6 + 1], 16.5);
    let rejected = run_law(s, evaluate).unwrap();
    let full_turn = boundary(Group::Se3, Boundary::FullTurn33).index;
    assert!(
        matches!(rejected.first_failure,Some((index,Failure::Unexpected(
        LieError::Host(GaError::IllConditioned{..})))) if index==full_turn)
    );
    let declared = LawSpec {
        expected_refusals: &[(Boundary::FullTurn33, RefusalKind::IllConditioned)],
        ..s
    };
    let ok = run_law(declared, evaluate).unwrap();
    assert!(ok.passed());
    assert_eq!(ok.refused_expected, 1);
    assert_eq!(ok.boundary, 30);
    assert!(
        ok.line("a46e31", "nightly")
            .unwrap()
            .contains(r#""refused_expected":1"#)
    );
    // An older fs-ga refused the 33 m translation. A stale guard entry
    // must fail even though the newer closed form now handles it.
    let stale = LawSpec {
        expected_refusals: &[
            (Boundary::Translation33, RefusalKind::IllConditioned),
            (Boundary::FullTurn33, RefusalKind::IllConditioned),
        ],
        ..s
    };
    let moved = run_law(stale, evaluate).unwrap();
    assert!(
        matches!(moved.first_failure,Some((i,Failure::ExpectedButMissing(
        RefusalKind::IllConditioned))) if i==full_turn-1)
    );
    let wrong = LawSpec {
        expected_refusals: &[(Boundary::FullTurn33, RefusalKind::NotUnit)],
        ..s
    };
    assert!(matches!(
        run_law(wrong, evaluate).unwrap().first_failure,
        Some((_, Failure::WrongRefusal(RefusalKind::NotUnit, _)))
    ));
    // A partial run must not silently skip a declared boundary.
    assert!(matches!(
        run_law(
            LawSpec {
                cases: full_turn,
                ..declared
            },
            evaluate
        ),
        Err(RunError::ExpectedBoundary(Boundary::FullTurn33))
    ));
}

#[test]
fn invalid_runs_and_nonfinite_outputs_cannot_pass() {
    let s = LawSpec {
        cases: 48,
        ..spec(Group::Se3)
    };
    let evaluate = |c: Case| associativity(c, false);
    for bad in [
        LawSpec { cases: 0, ..s },
        LawSpec { threads: 9, ..s },
        LawSpec { threads: 0, ..s },
        LawSpec { tol_ulp: 65, ..s },
        LawSpec {
            scalar: Scalar::Exact,
            ..s
        },
        LawSpec {
            expected_refusals: &[(Boundary::PlanarCut, RefusalKind::ChartCut)],
            ..s
        },
        LawSpec {
            expected_refusals: &[
                (Boundary::Identity, RefusalKind::NotUnit),
                (Boundary::Identity, RefusalKind::NotUnit),
            ],
            ..s
        },
    ] {
        assert!(run_law(bad, evaluate).is_err());
    }
    let actual = run_law(LawSpec { threads: 8, ..s }, |c| {
        if c.index == 35 {
            So3::try_from_quat(Quat {
                w: 2.,
                x: 0.,
                y: 0.,
                z: 0.,
            })?;
        }
        if c.index == 41 {
            return Ok(Residual::scalar(f64::NAN, 1., 1.));
        }
        evaluate(c)
    })
    .unwrap();
    assert!(!actual.passed());
    assert!(matches!(
        actual.first_failure,
        Some((
            35,
            Failure::Unexpected(LieError::Host(GaError::NotUnit { .. }))
        ))
    ));
    assert_eq!(actual.worst.unwrap().0, 41);
    let line = actual.line("a46e31", "nightly").unwrap();
    assert!(line.contains(r#""actual":"NotUnit""#));
    assert!(line.contains(r#""worst_ulp":null"#));
}
