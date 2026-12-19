#![forbid(unsafe_code)]

//! C-06. The independent certificates below inspect outputs, not solver branches.
#[path = "support/c06.rs"]
mod cone;
#[path = "support/c06_model.rs"]
mod model;
#[path = "support/c06_projection.rs"]
mod projection;

use cone::*;
use frob_core::exact::{Budget, linalg};
use model::{Factor, Model, Route, Spring};
use projection::{Point, check_projection, rotate, samples};
use std::{array::from_fn, io::Write};

macro_rules! law {
    ($name:ident, $s:ident, $body:block) => {
        #[test]
        fn $name() {
            fn check<$s: Model>() $body
            check::<Reference>();
        }
    };
}

law!(s1_projection_three_cases_exact, S, {
    let mut rng = samples("s1_projection_three_cases_exact");
    for i in 0..1000 {
        // Euclid's parametrization, with varying scale, signs and coefficients.
        let a = rng.i64_range(1, 2, 31);
        let b = rng.i64_range(2, 1, a - 1);
        let scale = q(rng.i64_range(3, 1, 64), rng.i64_range(4, 1, 64));
        let mu = q(rng.i64_range(5, 1, 16), rng.i64_range(6, 1, 16));
        let t = [a * a - b * b, 2 * a * b]
            .map(|z| mul(&scale, &Q::from(if rng.bool(7) { z } else { -z })));
        let r = mul(&scale, &(a * a + b * b).into());
        let inside = div(&r, &mu);
        let polar = sub(&0.into(), &mul(&mu, &r));
        let gap = if i % 10 == 0 { 0.into() } else { q(i + 1, 17) };
        let alpha = q(rng.i64_range(8, 1, 16), 17);
        let middle = add(&polar, &mul(&alpha, &sub(&inside, &polar)));
        for (case, n) in [add(&inside, &gap), sub(&polar, &gap), middle]
            .into_iter()
            .enumerate()
        {
            let x = [n, t[0].clone(), t[1].clone()];
            let p = S::project(&x, &r, &mu);
            let d = from_fn(|k| sub(&p[k], &x[k]));
            assert!(
                in_cone(&p, &mu) && in_cone(&d, &S::dual(&mu)) && dot(&p, &d).is_zero(),
                "KA-056 sample {i}, case {case}, x={x:?}, mu={mu}, p={p:?}"
            );
            let radius = match case {
                0 => {
                    assert_eq!(p, x);
                    r.clone()
                }
                1 => {
                    assert!(p.iter().all(Q::is_zero));
                    0.into()
                }
                _ => {
                    assert!(p[0].sign().is_gt());
                    mul(&p[0], &mu)
                }
            };
            assert_eq!(S::project(&p, &radius, &mu), p);
            assert_eq!(
                S::project(&x.map(|z| sub(&0.into(), &z)), &r, &S::dual(&mu)),
                d
            );
        }
    }
});

law!(s1_fixtures, S, {
    let project = |n| S::project(&[n, 1, 0].map(Q::from), &1.into(), &q(1, 2));
    assert_eq!(project(0), [q(2, 5), q(1, 5), 0.into()]);
    assert_eq!(project(-1), [0, 0, 0].map(Q::from));
    for n in [-1_i64, 0, 1] {
        assert_eq!(
            S::project(&[n, 0, 0].map(Q::from), &0.into(), &q(1, 2)),
            [n.max(0), 0, 0].map(Q::from)
        );
    }
});

law!(s2_idempotent_moreau, S, {
    check_projection(S::project_float);
});

law!(s3_jordan_identities, S, {
    let mut rng = samples("s3_jordan_identities");
    let j = S::jordan;
    for i in 0..1000 {
        let mut draw = || from_fn(|_| q(rng.i64_range(1, -16, 16), rng.i64_range(2, 1, 8)));
        let x = draw();
        let y = draw();
        let xx = j(&x, &x);
        assert_eq!(xx[0], dot(&x, &x), "spin square {i}");
        assert_eq!(j(&x, &y), j(&y, &x));
        assert_eq!(j(&x, &j(&xx, &y)), j(&xx, &j(&x, &y)));
        assert!(in_cone(&xx, &1.into()));
        assert_eq!(
            sub(&sq(&xx[0]), &norm2(&xx)),
            sq(&sub(&sq(&x[0]), &norm2(&x)))
        );
        // Construct a square root for arbitrary nonnegative square eigenvalues.
        let a = &x[0];
        let b = &y[0];
        let spectral = |u: &Q, v: &Q| {
            let delta = sub(u, v);
            [
                mul(&q(1, 2), &add(u, v)),
                mul(&q(3, 10), &delta),
                mul(&q(2, 5), &delta),
            ]
        };
        let root = spectral(a, b);
        assert_eq!(j(&root, &root), spectral(&sq(a), &sq(b)));
    }
});

law!(s4_hessian_psd, S, {
    let pivots = |m, j, k| {
        let h = S::hessian(m, j, k);
        linalg::ldlt(&mut Budget::default(), &h).unwrap().diagonal
    };
    assert_eq!(pivots([2, 3], [1, 0], 4.into()), [6, 3].map(Q::from));
    assert_eq!(pivots([2, 3], [1, 0], 0.into()), [2, 3].map(Q::from));
    assert!(pivots([2, 3], [1, 0], (-4).into())[0].sign().is_lt());
    let mut rng = samples("s4_hessian_psd");
    for i in 0..1000 {
        let mass = from_fn(|_| rng.i64_range(0, 1, 16));
        let j = from_fn(|_| rng.i64_range(1, -8, 8));
        let k = q(rng.i64_range(2, 0, 20), rng.i64_range(3, 1, 9));
        let psd = pivots([0, 0], j, k.clone());
        assert!(psd.iter().all(|p| !p.sign().is_lt()) && psd.iter().any(Q::is_zero));
        let pd = pivots(mass, j, k);
        assert!(
            pd.iter().all(|p| p.sign().is_gt()),
            "sample {i} pivots {pd:?}"
        );
    }
});

law!(s5_gradient_bound, S, {
    let mut rng = samples("s5_gradient_bound");
    for i in 0..1000 {
        let s = Spring {
            mass: from_fn(|_| 1. + 3. * rng.f64_unit(0)),
            free: from_fn(|_| 2. * rng.f64_unit(1) - 1.),
            jac: from_fn(|_| 2. * rng.f64_unit(2) - 1.),
            k: 8. * rng.f64_unit(3),
        };
        // Solve for the scalar compression first. The perturbed point
        // can fall on the opposite side of the one-sided spring.
        let u = s.jac[0] * s.free[0] + s.jac[1] * s.free[1];
        let c = s.jac[0].powi(2) / s.mass[0] + s.jac[1].powi(2) / s.mass[1];
        let impulse = -s.k * u.min(0.) / (1. + s.k * c);
        let optimum = from_fn(|j| s.free[j] + s.jac[j] * impulse / s.mass[j]);
        let g0 = S::gradient(&s, optimum);
        assert!(g0[0].hypot(g0[1]) <= 1e-13);
        let v = from_fn(|j| optimum[j] + 2. * rng.f64_unit(4) - 1.);
        let g = S::gradient(&s, v);
        let bound = g[0].hypot(g[1]) / s.mass[0].min(s.mass[1]);
        let error = (v[0] - optimum[0]).hypot(v[1] - optimum[1]);
        assert!(error <= bound + 1e-13, "case {i}: {error} > {bound}");
    }
});

law!(s6_factor_reuse_bound, S, {
    let mut rng = samples("s6_factor_reuse_bound");
    let factor = Factor::new();
    let mut max_bound = 0.0_f64;
    let mut max_error = 0.0_f64;
    let mut rounded_zero = false;
    for i in 0..1000 {
        let b = (1. + rng.f64_unit(1)) as f32;
        let c = (rng.f64_unit(2) - 0.5) as f32;
        let ([x, y], route) = S::response(&factor, [b, c]);
        let Route::Reused { bound } = route else {
            panic!("interior case {i} rerouted")
        };
        let [bf, cf, xf, yf] = [b, c, x, y].map(f64::from);
        // Independent inverse, evaluated exactly for these small binary inputs.
        let error = (xf - (3. * bf - cf) / 8.).hypot(yf - (3. * cf - bf) / 8.);
        let residual = f64::from(b - (3. * x + y)).hypot(f64::from(c - (x + 3. * y)));
        let u = 2.0_f64.powi(-24);
        let rho = (3. * xf.abs() + yf.abs() + bf.abs()).hypot(xf.abs() + 3. * yf.abs() + cf.abs())
            * (3. * u / (1. - 3. * u));
        assert_eq!(bound, (residual + rho) / 2.);
        assert!(error <= bound, "column {i}: {error} > {bound}");
        max_bound = max_bound.max(bound);
        max_error = max_error.max(error);
        rounded_zero |= residual == 0. && error > 0.;
    }
    assert!(rounded_zero);
    for (rhs, solution) in [
        ([1., 3.], [0.5, 0.5]),
        ([1., -3.], [1., -1.]),
        ([1., 1.], [0.25, 0.25]),
        ([-2., 1.], [0., 0.]),
        ([0., 0.], [0., 0.]),
    ] {
        let (x, route) = S::response(&factor, rhs);
        assert_eq!(route, Route::Rerouted, "KA-057 boundary crossed by {rhs:?}");
        assert_eq!(x, solution);
    }
    writeln!(
        std::io::stdout().lock(),
        "c06_reuse n=1000 max_error={max_error:e} max_bound={max_bound:e} rerouted=5"
    )
    .unwrap();
});

#[test]
fn s7_pyramid_excess() {
    check_ranking::<Reference>();
}

fn check_ranking<S: Model>() {
    let diagonal = [1_i64, 1];
    let box_squared = diagonal.iter().map(|x| x * x).sum::<i64>();
    assert_eq!(box_squared, 2);
    // Compare two designs at unit normal load. The axial design has 6/5
    // mechanical advantage. Squaring preserves this positive ranking.
    let axial_grip = S::traction_squared([3.into(), 0.into()], &1.into());
    let axial = mul(&sq(&q(6, 5)), &axial_grip);
    let oblique = S::traction_squared(diagonal.map(Q::from), &1.into());
    assert!(
        oblique < axial && axial < box_squared.into(),
        "KA-055: expected model-conditional ranking, cone={oblique}, axial={axial}"
    );
    assert_eq!(oblique, axial_grip);
    assert_eq!(oblique, 1.into());
    assert_eq!(S::traction_squared([q(3, 10), q(2, 5)], &q(3, 4)), q(1, 4));
    assert_eq!(S::traction_squared([q(3, 10), q(2, 5)], &q(1, 4)), q(1, 16));
}

law!(s8_impulse_in_cone, S, {
    let mut rng = samples("s8_impulse_in_cone");
    for i in 0..1000 {
        let v: Point = from_fn(|_| 2. * rng.f64_unit(0) - 1.);
        let mu = 0.125 + rng.f64_unit(1);
        for normal in [false, true] {
            let p = S::impulse(v, mu, normal);
            let rotated = S::impulse(rotate(v), mu, normal);
            assert!(p[0] >= 0. && p[1].hypot(p[2]) <= mu * p[0] + 1e-14);
            // Independent scalar potential from the maximizing ray. The
            // central difference also straddles the C1 active-set seams.
            let potential = |[n, a, b]: Point| {
                let r = a.hypot(b);
                if normal {
                    0.5 * n.min(0.).powi(2)
                } else if r <= -mu * n {
                    0.5 * (n * n + r * r)
                } else {
                    0.5 * (mu * r - n).max(0.).powi(2) / (1. + mu * mu)
                }
            };
            let h = 1e-7;
            for k in 0..3 {
                let mut plus = v;
                let mut minus = v;
                plus[k] += h;
                minus[k] -= h;
                let gradient = (potential(plus) - potential(minus)) / (2. * h);
                assert!((p[k] + gradient).abs() <= h, "case {i}, axis {k}, p={p:?}");
                assert!((rotated[k] - rotate(p)[k]).abs() < 1e-14);
            }
        }
    }
});
