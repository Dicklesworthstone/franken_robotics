#![forbid(unsafe_code)]

//! C-06 model-form checks on the existing contact implementation.
#[path = "../../frob-algebra/tests/support/c06_projection.rs"]
mod projection;

use frob_contact::{ContactProblem, LorentzImpulse, project_lorentz_cone, solve_lorentz_socp};
use projection::{Point, check_projection, rotate, samples};

#[test]
fn s2_contact_moreau() {
    check_projection(|[n, x, y], mu| {
        let p = project_lorentz_cone(LorentzImpulse::new(n, x, y), mu);
        [p.fn_n, p.ft1, p.ft2]
    });
}

fn solve(v_free: Point, mu: f64) -> Point {
    let problem = ContactProblem {
        v_free,
        mu,
        restitution: 0.,
        delassus: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
    };
    let result = solve_lorentz_socp(problem, 80, 1e-13).unwrap();
    let p = result.impulse;
    assert!(
        result.residual <= 1e-13 && p.in_lorentz_cone(mu, 1e-13),
        "{result:?}"
    );
    let [n, x, y] = result.v_post;
    assert!(n >= -1e-13 && (n * p.fn_n).abs() <= 1e-12);
    // Minimum power over the disk at the realized normal impulse.
    let power = x * p.ft1 + y * p.ft2;
    assert!(
        (power + mu * p.fn_n * x.hypot(y)).abs() <= 1e-12,
        "{result:?}"
    );
    [p.fn_n, p.ft1, p.ft2]
}

#[test]
fn s7_diagonal_ranking_is_model_conditional() {
    // Both designs saturate at unit load. The axial one has 6/5 leverage.
    let score = |[n, a, b]: Point, leverage: f64| {
        let [_, x, y] = solve([n, a, b], 1.);
        leverage * x.hypot(y)
    };
    let axial = score([-1., 3., 0.], 1.2);
    let diagonal = score([-1., 3., 3.], 1.);
    // Substitute independent tangent clamps for the disk in the second model.
    let pyramid = |a: f64, b: f64| a.clamp(-1., 1.).hypot(b.clamp(-1., 1.));
    let flipped = (diagonal > axial) != (pyramid(3., 3.) > 1.2 * pyramid(3., 0.));
    assert!(axial > diagonal && flipped);
    assert!((diagonal - 1.).abs() < 1e-13 && (axial - 1.2).abs() < 1e-13);
}

#[test]
fn s8_rotated_sliding_sticking_and_open() {
    let mut rng = samples("s8_rotated_sliding_sticking_and_open");
    for i in 0..1000 {
        let mu = 0.125 + rng.f64_unit(0);
        let v = match i {
            0 => [-1., 0., 0.],
            1 => [-1., mu, 0.],
            2 => [0., 1., 1.],
            _ => std::array::from_fn(|_| 2. * rng.f64_unit(1) - 1.),
        };
        let p = solve(v, mu);
        let rotated = solve(rotate(v), mu);
        let expected = rotate(p);
        for k in 0..3 {
            assert!(
                (rotated[k] - expected[k]).abs() <= 1e-12,
                "case {i} v={v:?} p={p:?}"
            );
        }
    }
}
