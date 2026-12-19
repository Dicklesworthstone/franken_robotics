#![forbid(unsafe_code)]

//! C-03, reference first. Compare against the raw mass points, not
//! just two inverse routines that could share a convention error.
#[path = "c03/exact.rs"]
mod exact;
#[path = "c03/shell.rs"]
mod shell;

use exact::*;
use shell::{Fill, Shape, Shell, ShellReference};
use std::array::from_fn;
use std::io::Write;

macro_rules! law {
    ($name:ident, $subject:ident, $body:block) => {
        #[test]
        fn $name() {
            fn check<$subject: Subject>() $body
            check::<Reference>();
        }
    };
}

law!(s1_roundtrip_exact, S, {
    let mut rng = Samples::new();
    for index in 0..1000 {
        let points = rng.points();
        let body = as_body(&points);
        let p = integrate(&points);
        assert_eq!(S::encode(&body), p, "KA-043 encode sample {index}");
        assert_eq!(S::decode(&p), body, "KA-043 inverse sample {index}");
        assert_eq!(
            S::decode(&S::encode(&body)),
            body,
            "KA-043 roundtrip sample {index}"
        );
    }
});

law!(s1_roundtrip_f64, S, {
    let mut rng = Samples::new();
    let mut worst = 0.0_f64;
    for index in 0..1000 {
        let b = as_body(&rng.points());
        let x = Body {
            m: approx(&b.m),
            h: b.h.each_ref().map(approx),
            inertia: b.inertia.each_ref().map(|row| row.each_ref().map(approx)),
        };
        let y = S::decode_float(&S::encode_float(&x));
        let values = |b: &Body<f64>| {
            [
                b.m,
                b.h[0],
                b.h[1],
                b.h[2],
                b.inertia[0][0],
                b.inertia[1][1],
                b.inertia[2][2],
                b.inertia[0][1],
                b.inertia[0][2],
                b.inertia[1][2],
            ]
        };
        for (a, b) in values(&x).into_iter().zip(values(&y)) {
            let delta = if a == 0.0 {
                (a - b).abs()
            } else {
                ((a - b) / a).abs()
            };
            assert!(
                delta <= 1e-12,
                "KA-043 sample {index}: {a} != {b}, relative {delta}"
            );
            worst = worst.max(delta);
        }
    }
    writeln!(
        std::io::stdout().lock(),
        "c03_round_trip n=1000 max_relative={worst:e}"
    )
    .unwrap();
});

law!(s2_ldlt_certificate, S, {
    let mut rng = Samples::new();
    for _ in 0..32 {
        let p = integrate(&rng.points());
        let c = S::certify(&p).unwrap();
        assert!(verifies(&p, &c));
        let mut edited = c.clone();
        edited.diagonal[1] = add(&edited.diagonal[1], &r(1, 1000000));
        assert!(!verifies(&p, &edited));
        let mut changed = c.clone();
        changed.lower[0][3] = 1.into();
        assert!(!verifies(&p, &changed));
        changed = c;
        changed.diagonal[1] = 0.into();
        assert!(!verifies(&p, &changed));
    }
    let collapsed = diag([1.into(), 0.into(), 1.into(), 1.into()]);
    assert_eq!(
        S::certify(&collapsed).unwrap_err(),
        Failure::Pivot(1, Some(0.into()))
    );
    let mut coupled = collapsed;
    coupled[1][2] = r(1, 2);
    assert_eq!(
        S::certify(&coupled).unwrap_err(),
        Failure::Factorization(frob_core::exact::Error::NotSymmetric)
    );
    coupled[2][1] = r(1, 2);
    let err = S::certify(&coupled).expect_err("nonzero column below zero pivot");
    assert_eq!(err, Failure::Pivot(1, None));
});

law!(s2_indefinite_rejected, S, {
    let p = diag([r(-1, 1_000_000), r(1, 250), r(1, 250), 1.into()]);
    let err = S::certify(&p).expect_err("FROB-REF-104 negative pivot");
    assert_eq!(err, Failure::Pivot(0, Some(r(-1, 1_000_000))));
});

law!(s2_triangle_violation, S, {
    let mut b = isotropic(r(1, 500));
    b.inertia[0][0] = r(1, 100);
    let err = S::certify(&S::encode(&b)).expect_err(
        "KA-043 fails: the observed value leaves the row's tolerance about its truth, FROB-REF-104",
    );
    assert_eq!(err, Failure::Pivot(0, Some(r(-3, 1000))));
});

fn ball() -> Ball {
    Ball {
        center: zero(),
        radius: r(1, 10),
    }
}

// The construction register resolves the literal #[test] in the source.
#[test]
fn s3_mass_support_refused() {
    fn check<S: Subject>() {
        let p = S::encode(&isotropic(r(1, 125)));
        assert!(verifies(&p, &S::certify(&p).unwrap()));
        assert_eq!(S::support(&p, None), Finding::NoEnvelope);
        assert_eq!(
            S::support(&p, Some(&ball())),
            Finding::Violated {
                needed: r(3, 250),
                available: r(1, 100)
            },
            "KA-044 fails: the observed value leaves the row's tolerance about its truth, CX-021 FROB-REF-106"
        );
    }
    check::<Reference>();
}

law!(s3_mass_support_equality, S, {
    let shell = S::encode(&isotropic(r(1, 150)));
    assert_eq!(
        S::support(&shell, Some(&ball())),
        Finding::Satisfied(0.into()),
        "KA-045 fails: the observed value leaves the row's tolerance about its truth"
    );
    let mut g = diag(from_fn(|_| 1.into()));
    g[0][3] = r(3, 50);
    let p = S::transport(&g, &S::encode(&isotropic(r(1, 1000))));
    assert_eq!(
        S::support(&p, Some(&ball())),
        Finding::Satisfied(r(49, 10000))
    );
    let centered = Ball {
        center: [r(3, 50), 0.into(), 0.into()],
        ..ball()
    };
    assert_eq!(
        S::support(&p, Some(&centered)),
        Finding::Satisfied(r(17, 2000))
    );
});

law!(s4_congruence, S, {
    let mut rng = Samples::new();
    let mirror = diag([1.into(), (-1).into(), 1.into(), 1.into()]);
    for sample in 0..48 {
        let x = rng.points();
        let p = integrate(&x);
        let g = if sample == 0 {
            mirror.clone()
        } else {
            rng.motion(sample % 2 == 1)
        };
        let moved = integrate(&move_points(&g, &x));
        assert_eq!(
            S::transport(&g, &p),
            moved,
            "C-03.S4 transported eight masses, sample {sample}"
        );
        assert!(verifies(&moved, &S::certify(&moved).unwrap()));
        let translated = Ball {
            center: from_fn(|i| g[i][3].clone()),
            ..ball()
        };
        assert_eq!(
            S::support(&moved, Some(&translated)),
            S::support(&p, Some(&ball()))
        );
    }
});

law!(s4_scaling, S, {
    let mut rng = Samples::new();
    let k = r(17, 3);
    for l in [r(1, 11), r(5, 2), r(9, 1)] {
        let points = rng.points();
        let scaled = points
            .clone()
            .map(|(mass, x)| (mul(&mass, &k), x.map(|xi| mul(&xi, &l))));
        let a = S::encode(&as_body(&points));
        let b = S::encode(&as_body(&scaled));
        assert!(verifies(&b, &S::certify(&b).unwrap()));
        for i in 0..4 {
            for j in 0..4 {
                let factor = match (i, j) {
                    (3, 3) => k.clone(),
                    (3, _) | (_, 3) => mul(&k, &l),
                    _ => mul(&k, &sq(&l)),
                };
                assert_eq!(b[i][j], mul(&a[i][j], &factor));
            }
        }
        for radius in [r(1, 10), r(3, 1)] {
            let scaled_ball = Ball {
                center: zero(),
                radius: mul(&l, &radius),
            };
            let target = match S::support(
                &a,
                Some(&Ball {
                    center: zero(),
                    radius,
                }),
            ) {
                Finding::Satisfied(v) => Finding::Satisfied(mul(&sq(&l), &v)),
                Finding::Violated { needed, available } => Finding::Violated {
                    needed: mul(&sq(&l), &needed),
                    available: mul(&sq(&l), &available),
                },
                Finding::NoEnvelope => panic!("ball lost"),
            };
            assert_eq!(S::support(&b, Some(&scaled_ball)), target);
        }
    }
});

law!(s5_geodesic_pd, S, {
    let a = [0.001_f64, 0.002, 0.003, 0.004];
    let b = [0.004_f64, 0.003, 0.002, 0.001];
    for k in 0..=11 {
        let s = f64::from(k) / 11.0;
        let p = S::diagonal_path(a, b, s);
        for (i, row) in p.iter().enumerate() {
            let expected = a[i].powf(1.0 - s) * b[i].powf(s);
            assert!(row[i] > 0.0 && (row[i] - expected).abs() <= 1e-12 * expected);
            for (j, x) in row.iter().enumerate().filter(|(j, _)| i != *j) {
                assert_eq!(*x, 0.0, "off-diagonal ({i},{j}), s={s}");
            }
        }
    }
});

fn box_edges() -> Vec3 {
    [r(2, 5), r(3, 10), r(1, 5)]
}

#[test]
fn s6_shell_closed_forms() {
    fn check<S: Shell>() {
        let rho = 2700.into();
        let t = r(1, 400);
        let edges = box_edges();
        let shell = S::shell(&Shape::Box(edges.clone()), &rho, &t).unwrap();
        assert_eq!(
            shell,
            shell::box_slabs(&edges, &t, &rho),
            "C-03.S6 exact disjoint slabs"
        );
        assert_eq!(shell.mass, r(275_967, 80_000));
        let one = 1.into();
        let a = r(3, 10);
        let h = r(7, 10);
        for (length, caps) in [(h.clone(), false), (Q::from(0), true), (h, true)] {
            let shape = match (length.is_zero(), caps) {
                (true, _) => Shape::Sphere(a.clone()),
                (false, true) => Shape::Capsule(a.clone(), length.clone()),
                _ => Shape::Cylinder(a.clone(), length.clone()),
            };
            let out = S::shell(&shape, &one, &t).unwrap();
            let outer = shell::axial_solid(&a, &length, caps);
            let inner_length = if caps {
                length
            } else {
                sub(&length, &mul(&2.into(), &t))
            };
            let inner = shell::axial_solid(&sub(&a, &t), &inner_length, caps);
            assert!(out.times_pi);
            assert_eq!(out.mass, sub(&outer[0], &inner[0]));
            assert_eq!(out.second, from_fn(|i| sub(&outer[i + 1], &inner[i + 1])));
        }
        let x = r(1, 1_000_000);
        let thin = S::shell(&Shape::Sphere(one.clone()), &one, &x).unwrap();
        let ratio = div(
            &add(&thin.second[0], &thin.second[1]),
            &mul(&r(2, 3), &thin.mass),
        );
        let u = sub(&one, &x);
        let expected = mul(
            &r(3, 5),
            &div(
                &sub(&one, &mul(&sq(&sq(&u)), &u)),
                &sub(&one, &mul(&sq(&u), &u)),
            ),
        );
        assert_eq!(ratio, expected);
        let deficit = sub(&one, &ratio);
        assert!(deficit.sign().is_gt() && sub(&mul(&2.into(), &x), &deficit).sign().is_gt());
        for t in [r(-1, 100), 0.into(), r(1, 10), r(11, 100)] {
            assert_eq!(
                S::shell(&Shape::Box(box_edges()), &rho, &t),
                Err("FROB-REF-105")
            );
        }
    }
    check::<ShellReference>();
}

#[test]
fn s7_solid_enclosure_flagged() {
    fn check<S: Shell>() {
        let mass_max = Q::from(100);
        let fill = |f| S::enclosure(box_edges(), &2700.into(), f, &mass_max);
        assert_eq!(
            fill(Some(Fill::Solid { intended: false })),
            Err("FROB-REF-168"),
            "KA-046 fails: the observed value leaves the row's tolerance about its truth, CX-022"
        );
        assert_eq!(fill(None), Err("FROB-REF-105"));
        let solid = fill(Some(Fill::Solid { intended: true })).unwrap();
        let wall = fill(Some(Fill::Shell(r(1, 400)))).unwrap();
        assert_eq!(solid.mass, r(324, 5));
        assert_eq!(wall.mass, r(275_967, 80_000));
        let at_bound = S::enclosure(
            box_edges(),
            &2700.into(),
            Some(Fill::Solid { intended: false }),
            &r(1296, 5),
        );
        assert_eq!(at_bound.as_ref(), Ok(&solid));
        let ratio = div(&solid.mass, &wall.mass);
        assert_eq!(format!("{:.1}", approx(&ratio)), "18.8");
        assert_eq!(format!("{:.2}", approx(&wall.mass)), "3.45");
        writeln!(
            std::io::stdout().lock(),
            "c03_box solid_kg={} shell_kg={} ratio={:.1}",
            solid.mass,
            wall.mass,
            approx(&ratio)
        )
        .unwrap();
    }
    check::<ShellReference>();
}
