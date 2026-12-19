//! Shared by the reference suite and the live frob-contact projection.
use frob_core::testkit::prop::{Gen, base_seed};
use std::io::Write;

pub type Point = [f64; 3];

pub fn samples(name: &str) -> Gen {
    let seed =
        std::env::var("FROB_TEST_SEED").map_or(0, |s| s.parse().expect("decimal FROB_TEST_SEED"));
    Gen::new(base_seed("frob-algebra", name, seed), 0)
}

pub fn rotate([n, a, b]: Point) -> Point {
    [n, 0.6 * a - 0.8 * b, 0.8 * a + 0.6 * b]
}

pub fn check_projection(project: impl Fn(Point, f64) -> Point) {
    for mu in [0.125, 0.5, 1., 4.] {
        assert_eq!(project([0.; 3], mu), [0.; 3]);
        assert_eq!(project([-1., 0., 0.], mu), [0.; 3]);
        assert_eq!(project([1., 0., 0.], mu), [1., 0., 0.]);
    }
    let mut rng = samples("s2_idempotent_moreau");
    let mut worst = 0.0_f64;
    let mut counts = [0_u32; 3];
    for i in 0..1_000_000 {
        let mu = 0.125 + 3.875 * rng.f64_unit(0);
        let scale = 2.0_f64.powi(rng.i64_range(1, -32, 32) as i32);
        let x: Point = std::array::from_fn(|_| (2. * rng.f64_unit(2) - 1.) * scale);
        let r = x[1].hypot(x[2]);
        let inside = r <= mu * x[0];
        let polar = mu * r <= -x[0];
        counts[if inside {
            0
        } else if polar {
            1
        } else {
            2
        }] += 1;
        let p = project(x, mu);
        let d: Point = std::array::from_fn(|k| p[k] - x[k]);
        let pp = project(p, mu);
        let dual = project(x.map(|v| -v), mu.recip());
        let rotated = project(rotate(x), mu);
        let expected = rotate(p);
        // Signed distances to the two cone sides. Use the spacing of the
        // input norm for residuals whose exact value is zero.
        let length = x[0].hypot(r);
        if length == 0. {
            assert_eq!(p, [0.; 3]);
            continue;
        }
        let ulp = length.next_up() - length;
        let h = mu.hypot(1.);
        let dot = p[0] * d[0] + p[1] * d[1] + p[2] * d[2];
        let errors = [
            (p[1].hypot(p[2]) - mu * p[0]) / h,
            (mu * d[1].hypot(d[2]) - d[0]) / h,
            dot.abs() / length,
        ];
        let mut check = |error: f64| {
            let units = error / ulp;
            assert!(
                units.is_finite() && units <= 64.,
                "case {i} mu={mu} x={x:?} p={p:?} dual={dual:?} residual={units} ulp"
            );
            worst = worst.max(units);
        };
        for error in errors {
            check(error);
        }
        for k in 0..3 {
            check((pp[k] - p[k]).abs());
            check((dual[k] - d[k]).abs());
            check((rotated[k] - expected[k]).abs());
            if inside || polar {
                check((p[k] - if inside { x[k] } else { 0. }).abs());
            }
        }
    }
    assert!(counts.iter().all(|&n| n > 0));
    writeln!(
        std::io::stdout().lock(),
        "c06_projection n=1000000 max_ulp={worst} cases={counts:?}"
    )
    .unwrap();
}
