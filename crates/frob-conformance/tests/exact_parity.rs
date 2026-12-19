//! Cross-layer oracle. Geometry is exact in frob-algebra and evaluated
//! independently in binary64 by the production frob-lie operations.

use frob_algebra::{
    field::ExactIsometry,
    symmetry::{Screw, transform_inertia, transform_screw, transform_wrench},
};
use frob_core::exact::{Budget, Int, Rational as Q};
use frob_lie::{Isometry, Mat3, Parity, Twist, Vec3, Wrench};
use std::{
    array::from_fn,
    io::{self, Write},
};

fn rational(n: i64, d: i64, b: &mut Budget) -> Q {
    Q::new(Int::from(n), Int::from(d), b).unwrap()
}

fn real(q: &Q) -> f64 {
    // All numerators and denominators of this oracle are < 2^53.
    assert!(q.numerator().bit_len() <= 53 && q.denominator().bit_len() <= 53);
    q.numerator().to_string().parse::<f64>().unwrap()
        / q.denominator().to_string().parse::<f64>().unwrap()
}

fn v(q: &[Q; 3]) -> Vec3 {
    Vec3::new(real(&q[0]), real(&q[1]), real(&q[2]))
}

fn check(a: f64, q: &Q, peak: &mut f64) {
    let b = real(q);
    let err = (a - b).abs() / b.abs().max(1.);
    *peak = peak.max(err);
    assert!(err < 1e-12, "isometry mismatch {a:?} vs {q:?}");
}

fn compare(x: Vec3, q: &[Q; 3], peak: &mut f64) {
    for (a, b) in [x.x, x.y, x.z].into_iter().zip(q) {
        check(a, b, peak)
    }
}

#[test]
fn exact_parity_matches_frob_lie() {
    let mut budget = Budget::default();
    let mut peak = 0.;
    let mut counts = [0; 2];
    for n in 0..1000_i64 {
        let (a, b, c) = [(3, 4, 5), (5, 12, 13), (7, 24, 25), (8, 15, 17)][(n as usize / 2) % 4];
        let sign = if n % 2 == 0 { 1 } else { -1 };
        let parity = if sign > 0 {
            Parity::Proper
        } else {
            Parity::Improper
        };
        counts[(n % 2) as usize] += 1;
        // Conjugate a rational rotation-reflection by a cyclic shuffle.
        let base = [[a, -b, 0], [b, a, 0], [0, 0, c * sign]];
        let r = (n as usize / 8) % 3;
        let p = from_fn(|i| from_fn(|j| rational(base[(i + r) % 3][(j + r) % 3], c, &mut budget)));
        let mut vecq = |a: [i64; 3], d| a.map(|x| rational(x, d, &mut budget));
        let t = vecq([n - 500, n % 11 - 5, 3 - n % 17], 53);
        let w = vecq([1 + n % 19, -2 - n % 23, n % 7], 13);
        let u = vecq([n % 31 - 7, n % 29 + 1, n % 37 - 8], 17);
        let mat = Mat3 {
            m: from_fn(|i| real(&p[i / 3][i % 3])),
        };
        let s = Isometry::from_orthogonal(mat, v(&t), parity).unwrap();
        let g = ExactIsometry::new(&mut budget, p, t).unwrap();
        assert_eq!(s.parity().sign(), g.determinant());
        compare(
            s.polar(v(&u)),
            &g.polar(&mut budget, &u).unwrap(),
            &mut peak,
        );
        compare(
            s.point(v(&u)),
            &g.point(&mut budget, &u).unwrap(),
            &mut peak,
        );
        compare(
            s.axial(v(&w)),
            &g.axial(&mut budget, &w).unwrap(),
            &mut peak,
        );
        let twist = s.twist(Twist::new(v(&w), v(&u)));
        let exact = transform_screw(
            &mut budget,
            &g,
            &Screw {
                angular: w.clone(),
                linear: u.clone(),
            },
        )
        .unwrap();
        compare(twist.angular, &exact.angular, &mut peak);
        compare(twist.linear, &exact.linear, &mut peak);
        let wrench = s.wrench(Wrench::new(v(&w), v(&u)));
        let (moment, force) = transform_wrench(&mut budget, &g, &w, &u).unwrap();
        compare(wrench.torque, &moment, &mut peak);
        compare(wrench.force, &force, &mut peak);
        // Positive second moment with nonzero mixed and first moments.
        let j = [[7, 1, 0, -2], [1, 9, -2, 1], [0, -2, 8, 1], [-2, 1, 1, 6]]
            .map(|row| row.map(Q::from));
        let image = transform_inertia(&mut budget, &g, &j).unwrap();
        let got = s.pseudo_inertia(from_fn(|i| from_fn(|jcol| real(&j[i][jcol]))));
        for (a, b) in got.into_iter().flatten().zip(image.iter().flatten()) {
            check(a, b, &mut peak)
        }
    }
    assert_eq!(counts, [500, 500]);
    writeln!(
        io::stdout().lock(),
        "mechanical_parity proper={} improper={} peak_relative={peak:e}",
        counts[0],
        counts[1]
    )
    .unwrap();
}
