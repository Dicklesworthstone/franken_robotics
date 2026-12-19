//! T-20. The base coordinates are u/4 and v/4, both rational. For this
//! affine connection the leg exponent coefficients have denominator 4.
//! Degree-two exponential coefficients divide 2*4². Keep exactly that
//! common denominator and check divisibility before every reduction.

use frob_lie::{So3Tangent, Vec3, connection::curvature_form};
use std::io::Write as _;

type Matrix = [[i128; 3]; 3];
type Series = [Matrix; 6];
const ONE: usize = 0;
const A: usize = 1;
const B: usize = 2;
const AB: usize = 4;
const EXPONENTS: [(u8, u8); 6] = [(0, 0), (1, 0), (0, 1), (2, 0), (1, 1), (0, 2)];
const Q: i128 = 4;
const DEN: i128 = 2 * Q * Q;
const ZERO: Matrix = [[0; 3]; 3];
const I: Matrix = [[DEN, 0, 0], [0, DEN, 0], [0, 0, DEN]];

fn skew([x, y, z]: [i128; 3]) -> Matrix {
    [[0, -z, y], [z, 0, -x], [-y, x, 0]]
}

fn multiply(left: &Series, right: &Series) -> Option<Series> {
    let mut result = [ZERO; 6];
    for (l, &(a, b)) in EXPONENTS.iter().enumerate() {
        for (r, &(c, d)) in EXPONENTS.iter().enumerate() {
            let Some(i) = EXPONENTS.iter().position(|&p| p == (a + c, b + d)) else {
                continue;
            };
            for (row, lhs) in result[i].iter_mut().zip(left[l]) {
                for (j, entry) in row.iter_mut().enumerate() {
                    for (x, rhs) in lhs.iter().zip(right[r]) {
                        *entry = entry.checked_add(x.checked_mul(rhs[j])?)?;
                    }
                }
            }
        }
    }
    for x in result.iter_mut().flatten().flatten() {
        if *x % DEN != 0 {
            return None;
        }
        *x /= DEN;
    }
    Some(result)
}

fn exponential(variable: usize, linear: [i128; 3], mixed: [i128; 3]) -> Series {
    let mut x = [ZERO; 6];
    x[variable] = skew(linear.map(|v| v * (DEN / Q)));
    x[AB] = skew(mixed.map(|v| v * (DEN / Q)));
    let square = multiply(&x, &x).expect("degree-two exponential square");
    x[ONE] = I;
    for (z, s) in x
        .iter_mut()
        .flatten()
        .flatten()
        .zip(square.into_iter().flatten().flatten())
    {
        assert_eq!(s % 2, 0);
        *z = z.checked_add(s / 2).expect("exact leg coefficient");
    }
    x
}

fn rectangle(u: i32, v: i32) -> Matrix {
    // A1 = ex + y ez, A2 = ey + 2x ex. Each leg holds the coordinate
    // transverse to it fixed. Its midpoint is thus also the exact average.
    let (x, y) = (i128::from(u), i128::from(v));
    let first = [Q, 0, y];
    let second = [2 * x, Q, 0];
    let legs = [
        exponential(A, first.map(|n| -n), [0; 3]),
        exponential(B, second.map(|n| -n), [-2 * Q, 0, 0]),
        exponential(A, first, [0, 0, Q]),
        exponential(B, second, [0; 3]),
    ];
    let mut p = [ZERO; 6];
    p[ONE] = I;
    for leg in legs {
        p = multiply(&p, &leg).expect("representable exact product of leg series");
    }
    for (index, matrix) in p.iter().enumerate() {
        if index == ONE {
            assert_eq!(*matrix, I);
        } else if index != AB {
            assert_eq!(*matrix, ZERO);
        }
    }
    p[AB]
}

pub(super) fn coefficients(
    u: i32,
    v: i32,
    form: impl Fn(So3Tangent, So3Tangent, So3Tangent, So3Tangent) -> So3Tangent,
) -> (Matrix, Matrix) {
    // For the asserted range all kernel inputs and intermediate operations
    // are dyadic integers with at most 49 significant bits, hence exact.
    assert!(u.unsigned_abs() <= (1 << 21) && v.unsigned_abs() <= (1 << 21));
    let k = form(
        So3Tangent::new(Vec3::new(1., 0., f64::from(v) / 4.)),
        So3Tangent::new(Vec3::new(f64::from(u) / 2., 1., 0.)),
        So3Tangent::new(Vec3::new(2., 0., 0.)),
        So3Tangent::new(Vec3::new(0., 0., 1.)),
    )
    .angular;
    let mapped = [k.x, k.y, k.z].map(|value| {
        let scaled = -value * (DEN as f64);
        assert!(scaled.is_finite() && scaled.abs() < 2f64.powi(49));
        assert_eq!(scaled.fract(), 0.);
        scaled as i128
    });
    (rectangle(u, v), skew(mapped))
}

#[test]
fn curvature_truncated_series_exact() {
    let limit = 1 << 21;
    for (x, y) in [
        (0, 0),
        (1, -3),
        (-4, 6),
        (limit, -limit),
        (-limit, limit - 1),
        (limit - 1, limit),
    ] {
        let (ordered, predicted) = coefficients(x, y, curvature_form);
        assert_eq!(ordered, predicted);
    }
    // Independent rational anchor at zero: (−2,0,+2), denominator 32.
    assert_eq!(rectangle(0, 0), skew([-2 * DEN, 0, 2 * DEN]));
    let mut bad = [ZERO; 6];
    bad[ONE][0][0] = 1;
    assert!(multiply(&bad, &bad).is_none(), "no truncated divisions");
    bad[ONE][0][0] = i128::MAX;
    assert!(multiply(&bad, &bad).is_none(), "no overflowing products");
    let observed = rectangle(0, 0)[1][0] / DEN;
    writeln!(
        std::io::stdout().lock(),
        "curvature_fixture exact measured={observed} expected=2 relative=0 threshold=0"
    )
    .expect("write rational fixture");
}

#[test]
fn general_rational_minors_recover_the_oriented_rectangle() {
    use frob_lie::exact::{Budget, Int, Rational, linalg};
    // Independently form each component of A1 × A2 from the 2x2
    // determinant in its complementary oriented plane, then subtract
    // the curl (2,0,-1). Compare the signed entries, including the
    // denominator, against all four ordered exponential legs.
    let mut budget = Budget::new("T-20 curvature minors", "u,v in [-2^21,2^21]", 128);
    for (u, v) in [
        (0, 0),
        (1, -3),
        (-4, 6),
        (1 << 21, -(1 << 21)),
        (-(1 << 21), (1 << 21) - 1),
    ] {
        let q = |n: i64| Rational::from(n);
        let first = [
            q(1),
            q(0),
            q(i64::from(v)).divide(&q(4), &mut budget).unwrap(),
        ];
        let second = [
            q(i64::from(u)).divide(&q(2), &mut budget).unwrap(),
            q(1),
            q(0),
        ];
        let (ordered, host) = coefficients(u, v, curvature_form);
        assert_eq!(ordered, host);
        for (i, curl) in [2, 0, -1].into_iter().enumerate() {
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            let minor = [
                vec![first[j].clone(), first[k].clone()],
                vec![second[j].clone(), second[k].clone()],
            ];
            let area = linalg::determinant(&mut budget, &minor)
                .unwrap()
                .minus(&q(curl), &mut budget)
                .unwrap();
            let value =
                Rational::new(Int::from(ordered[k][j]), Int::from(DEN), &mut budget).unwrap();
            assert_eq!(value, area, "u={u}, v={v}, axis={i}");
            assert_eq!(ordered[j][k], -ordered[k][j]);
        }
    }
    assert!((40..=128).contains(&budget.peak_bits()));
}
