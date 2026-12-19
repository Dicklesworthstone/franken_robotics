use super::*;
use frob_lie::{LieError, Se3, So2};

fn pose(map: &JointMap, values: &[f64]) -> Se3 {
    map.joint_transform(&map.coordinates(values).unwrap())
        .unwrap()
}

fn components(g: Se3) -> [f64; 7] {
    let r = *g.rotation().as_quat();
    let t = g.translation();
    [r.w, r.x, r.y, r.z, t.x, t.y, t.z]
}

fn is_abelian(class: &HerveClass) -> bool {
    !matches!(
        class,
        HerveClass::Spherical
            | HerveClass::PlanarGliding
            | HerveClass::TranslatingScrew { .. }
            | HerveClass::Schoenflies
            | HerveClass::Se3
    )
}

#[test]
fn bch_second_order_sign() {
    let map = verdict((0..3).map(axis).collect()).joint_map().unwrap();
    let h = 1e-3;
    let mixed = pose(&map, &[h, h, 0.]).log().angular.z;
    let expected = |i, j| {
        let z = bracket(&axis(i), &axis(j)).unwrap()[2]
            .to_f64_exact()
            .unwrap();
        0.5 * h * h * z
    };
    assert!((mixed - expected(0, 1)).abs() < h.powi(4));
    assert!((mixed - expected(1, 0)).abs() > 0.9 * h * h);
}

#[test]
fn abelian_map_adds() {
    for (class, rows) in fixtures() {
        if is_abelian(&class) {
            let n = rows.len();
            let map = verdict(rows).joint_map().unwrap();
            let a = pose(&map, &vec![0.4375; n]);
            let b = pose(&map, &vec![-0.125; n]);
            let direct = pose(&map, &vec![0.3125; n]);
            for (x, y) in components(a.compose(b).unwrap())
                .iter()
                .zip(components(direct))
            {
                assert!((x - y).abs() < 64. * f64::EPSILON, "{class:?}");
            }
        }
    }
}

#[test]
fn closed_map_stays_in_span() {
    for (class, rows) in fixtures() {
        let n = rows.len();
        let map = verdict(rows).joint_map().unwrap();
        let g = pose(&map, &vec![0.2; n]);
        let h = pose(&map, &[0.15, -0.23, 0.09, 0.06, 0.01, 0.02][..n]);
        let x = g.compose(h).unwrap().log().to_array();
        for (a, b) in x.iter().zip(oracle::project(&map, x)) {
            assert!((a - b).abs() < 64. * f64::EPSILON, "{class:?}");
        }
    }
}

#[test]
fn motion_subspace_matches_duals() {
    let mut joints = fixtures().map(|(_, s)| s).to_vec();
    joints.push(vec![axis(0), axis(1)]);
    let mut offset = axis(2);
    offset[4] = (-1).into();
    joints.push(vec![axis(2), offset]);
    for rows in joints {
        let n = rows.len();
        let map = verdict(rows).joint_map().unwrap();
        let q = &[0.17, 0.02, -0.21, 0.19, 0.34, 0.01][..n];
        let actual = map.motion_subspace(&map.coordinates(q).unwrap()).unwrap();
        assert_eq!(actual.len(), n);
        for (a, b) in actual.into_iter().zip(oracle::derivative(&map, q)) {
            for (x, y) in a.to_array().into_iter().zip(b) {
                assert!((x - y).abs() <= 64. * f64::EPSILON, "got {x} expected {y}");
            }
        }
    }
}

#[test]
fn coordinate_kinds_order_and_turns_survive_compilation() {
    let v = verdict(vec![axis(0), axis(1)]);
    let m = v.joint_map().unwrap();
    let reversed = verdict(vec![axis(1), axis(0)]).joint_map().unwrap();
    assert_ne!(
        components(pose(&m, &[0.4, 0.5])),
        components(pose(&reversed, &[0.5, 0.4]))
    );
    assert!(matches!(
        m.joint_transform(&[]),
        Err(MapError::Arity {
            expected: 2,
            actual: 0
        })
    ));
    assert!(matches!(
        m.joint_transform(&[Coordinate::Scalar(0.); 2]),
        Err(MapError::CoordinateKind {
            index: 0,
            revolute: true
        })
    ));
    assert!(matches!(
        m.coordinates(&[0., f64::NAN]),
        Err(MapError::NonFinite { index: 1 })
    ));
    let turn = Coordinate::Revolute(So2::try_from_unit_complex(1., 0., 1).unwrap());
    let z = Coordinate::Revolute(So2::from_angle(0.).unwrap());
    assert_eq!(
        components(m.joint_transform(&[turn, z]).unwrap()),
        components(Se3::identity())
    );
    let mut scaled = axis(2);
    scaled[2] = q(1, 2);
    let scaled = verdict(vec![scaled]).joint_map().unwrap();
    assert!(
        scaled
            .joint_transform(&[turn])
            .unwrap()
            .rotation()
            .as_quat()
            .z
            .abs()
            > 0.999
    );
    let mut screw = axis(2);
    screw[5] = q(1, 200);
    let h = verdict(vec![screw]).joint_map().unwrap();
    let tau = std::f64::consts::TAU;
    assert!((pose(&h, &[tau]).translation().z - tau / 200.).abs() < f64::EPSILON);
    assert!(matches!(
        h.motion_subspace(&[turn]),
        Err(MapError::CoordinateKind {
            index: 0,
            revolute: false
        })
    ));
}

#[test]
fn scaled_revolutes_retain_the_low_turn_bits() {
    let mut half = axis(2);
    half[2] = q(1, 2);
    // Offset axis through (2,0,0). Translation must follow the winding too.
    half[4] = q(-1, 1);
    let half = verdict(vec![half]).joint_map().unwrap();
    let theta = 0.375_f64;
    let read = |m: &JointMap, n| {
        let angle = So2::try_from_unit_complex(theta.cos(), theta.sin(), n).unwrap();
        m.joint_transform(&[Coordinate::Revolute(angle)]).unwrap()
    };
    for n in [i64::MIN, i64::MAX, (1_i64 << 53) + 1, -(1_i64 << 53) - 1] {
        let g = read(&half, n);
        let t = theta / 2. + std::f64::consts::PI * n.rem_euclid(2) as f64;
        assert!((g.translation().x - 2. * (1. - t.cos())).abs() < 64. * f64::EPSILON);
        assert!((g.translation().y + 2. * t.sin()).abs() < 64. * f64::EPSILON);
    }
    let mut oblique = axis(0);
    oblique[1] = 1.into();
    let oblique = verdict(vec![oblique]).joint_map().unwrap();
    // Fractional parts of n*sqrt(2) independently rounded at 104 decimal digits.
    for (n, phase) in [
        (i64::MIN, -0.349_571_806_252_508_4),
        (i64::MAX, -0.064_641_756_120_586_67),
        (-(1_i64 << 53) - 1, 0.456_538_808_909_861_5),
    ] {
        let expected = pose(
            &oblique,
            &[theta + phase * std::f64::consts::TAU / std::f64::consts::SQRT_2],
        );
        for (a, b) in components(read(&oblique, n))
            .into_iter()
            .zip(components(expected))
        {
            assert!(
                (a - b).abs() < 64. * f64::EPSILON,
                "n={n} actual={a} expected={b}"
            );
        }
    }
}

#[test]
fn cayley_step_respects_each_angular_bound() {
    let map = verdict(vec![axis(2), axis(3)]).joint_map().unwrap();
    let g = map.joint_step(&[0.25, 0.125], 0.01).unwrap();
    let mut expected = Se3::identity();
    for (s, v) in map.generators().zip([0.25, 0.125]) {
        expected = frob_lie::cay_step(expected, s.scale(v), 0.01).unwrap();
    }
    assert_eq!(components(g), components(expected));
    assert!(
        matches!(map.joint_step(&[1e4,0.],1.), Err(MapError::Lie(e)) if e.component_index()==Some(0))
    );
    assert!(matches!(
        map.joint_step(&[1., 0.], -1.),
        Err(MapError::Lie(LieError::InvalidStep { .. }))
    ));
}

#[test]
fn rational_conversion_rounds_once_and_refuses_lost_components() {
    let mut budget = Budget::default();
    let n = Int::one().times_pow2(2048);
    let q = |a, b| Q::new(a, b, &mut Budget::default()).unwrap();
    let map = |x| {
        let mut a = axis(3);
        a[4] = x;
        verdict(vec![a]).joint_map()
    };
    // Numerator and denominator each exceed f64, but their quotient is
    // representable after rounding, with no intermediate infinities.
    let large = q(&n + &Int::one(), &n - &Int::one());
    assert_eq!(
        map(large).unwrap().generators().next().unwrap().linear.y,
        1.
    );
    let half = q(Int::one(), Int::one().times_pow2(53));
    let tie = Q::from(1).plus(&half, &mut budget).unwrap();
    assert_eq!(map(tie).unwrap().generators().next().unwrap().linear.y, 1.);
    let tiny = q(Int::one(), Int::one().times_pow2(1075));
    assert!(matches!(
        map(tiny),
        Err(MapError::Unrepresentable {
            index: 0,
            component: 4
        })
    ));
    let huge = q(n, Int::one());
    assert!(matches!(
        map(huge),
        Err(MapError::Unrepresentable {
            index: 0,
            component: 4
        })
    ));
}

#[cfg(feature = "testkit")]
mod ledger {
    use super::*;
    use frob_lie::testkit::{Case, Group, LawId, LawSpec, Residual, Scalar, run_law};
    use std::io::Write;

    fn campaign(full: bool) {
        let maps = fixtures().map(|(c, rows)| (c, verdict(rows).joint_map().unwrap()));
        let mut spec = LawSpec::new(LawId::Subgroups, Group::Se3, Scalar::F64)
            .configured()
            .unwrap();
        if !full {
            spec.cases = spec.cases.min(1024);
        }
        let report = run_law(spec, |case: Case| {
            let (class, map) = &maps[case.index as usize % maps.len()];
            let n = map.generators().len();
            let mut rng = case.stream(0, 47);
            let mut draw = || {
                (0..n)
                    .map(|_| 0.7 * (rng.next_f64() - 0.5))
                    .collect::<Vec<_>>()
            };
            let a = draw();
            let b = draw();
            let product = (case.ops.compose)(pose(map, &a), pose(map, &b))?;
            let x = product.log().to_array();
            let mut worst = Residual::vector(x, oracle::project(map, x));
            // Group coordinates include a unit quaternion. Retain that
            // scale when comparing the two equivalent product maps.
            if is_abelian(class) {
                let sum = a.iter().zip(&b).map(|(x, y)| x + y).collect::<Vec<_>>();
                worst = worst.worst(Residual::components(
                    components(product),
                    components(pose(map, &sum)),
                    1.,
                ));
            }
            let cols = map.motion_subspace(&map.coordinates(&a).unwrap()).unwrap();
            let expected = oracle::derivative(map, &a);
            assert_eq!(cols.len(), expected.len());
            for (actual, want) in cols.iter().zip(expected) {
                worst = worst.worst(Residual::components(actual.to_array(), want, 1.));
            }
            Ok(worst)
        })
        .unwrap();
        if full || !report.passed() {
            let line = report
                .line(
                    option_env!("FROB_GIT_REV").unwrap_or("unlabelled"),
                    option_env!("RUSTUP_TOOLCHAIN").unwrap_or("unlabelled"),
                )
                .unwrap();
            writeln!(std::io::stdout().lock(), "marrow_subgroups {line}")
                .expect("write subgroup law receipt");
            if let Some((i, _)) = report.first_failure {
                let (family, rows) = &fixtures()[i as usize % 12];
                let g = subgroup(rows.clone());
                assert!(
                    report.passed(),
                    "case={i} family={family:?} basis={rows:?} reduced={:?}",
                    g.reduced
                );
            }
        }
        assert!(report.passed());
        assert_eq!(report.cases, spec.cases);
    }

    #[test]
    fn subgroups_debug_smoke() {
        campaign(false);
    }

    #[test]
    #[ignore = "KA-247 full E0 campaign via marrow_laws.sh --suite subgroups"]
    fn subgroups_million() {
        campaign(true);
    }
}
