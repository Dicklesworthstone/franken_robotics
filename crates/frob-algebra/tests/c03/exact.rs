//! Reference over Q, independent of the production cone. Rows and columns
//! 0..3 are length coordinates. The last homogeneous coordinate carries mass.
pub use frob_core::exact::Rational as Q;
use frob_core::exact::{Budget, Error, linalg};
use std::array::from_fn;

pub fn r(n: i64, d: i64) -> Q {
    Q::new(n.into(), d.into(), &mut Budget::default()).unwrap()
}
pub fn add(x: &Q, y: &Q) -> Q {
    x.plus(y, &mut Budget::default()).unwrap()
}
pub fn sub(x: &Q, y: &Q) -> Q {
    x.minus(y, &mut Budget::default()).unwrap()
}
pub fn mul(x: &Q, y: &Q) -> Q {
    x.times(y, &mut Budget::default()).unwrap()
}
pub fn div(x: &Q, y: &Q) -> Q {
    x.divide(y, &mut Budget::default()).unwrap()
}
pub fn sq(x: &Q) -> Q {
    mul(x, x)
}
pub fn sum(xs: impl Iterator<Item = Q>) -> Q {
    xs.fold(0.into(), |x, y| add(&x, &y))
}
// Only for displaying results or feeding the floating round trip.
pub fn approx(x: &Q) -> f64 {
    x.numerator().to_string().parse::<f64>().unwrap()
        / x.denominator().to_string().parse::<f64>().unwrap()
}
pub type Vec3 = [Q; 3];
pub type Matrix<T = Q> = [[T; 4]; 4];
pub type Certificate = linalg::Ldlt<Q>;

#[derive(Debug, PartialEq)]
pub struct Body<T = Q> {
    pub m: T,
    pub h: [T; 3],
    pub inertia: [[T; 3]; 3],
}

pub struct Ball {
    pub center: Vec3,
    pub radius: Q,
}
#[derive(Debug, PartialEq)]
pub enum Finding {
    NoEnvelope,
    Satisfied(Q),
    Violated { needed: Q, available: Q },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    // First bad pivot, and the minimum eigenvalue for a diagonal matrix.
    Pivot(usize, Option<Q>),
    // Arithmetic or malformed input is not a verdict about physical inertia.
    Factorization(Error),
}

pub trait Subject {
    fn encode(b: &Body) -> Matrix;
    fn decode(p: &Matrix) -> Body;
    fn encode_float(b: &Body<f64>) -> Matrix<f64>;
    fn decode_float(p: &Matrix<f64>) -> Body<f64>;
    fn certify(p: &Matrix) -> Result<Certificate, Failure>;
    fn support(p: &Matrix, ball: Option<&Ball>) -> Finding;
    fn transport(g: &Matrix, p: &Matrix) -> Matrix;
    fn diagonal_path(a: [f64; 4], b: [f64; 4], s: f64) -> Matrix<f64>;
}

pub struct Reference;

pub fn diag(x: [Q; 4]) -> Matrix {
    from_fn(|i| from_fn(|j| if i == j { x[i].clone() } else { 0.into() }))
}
pub fn zero() -> Vec3 {
    from_fn(|_| 0.into())
}
pub fn isotropic(moment: Q) -> Body {
    Body {
        m: 1.into(),
        h: zero(),
        inertia: from_fn(|i| from_fn(|j| if i == j { moment.clone() } else { 0.into() })),
    }
}
pub fn transpose(a: &Matrix) -> Matrix {
    from_fn(|i| from_fn(|j| a[j][i].clone()))
}
pub fn product(a: &Matrix, b: &Matrix) -> Matrix {
    from_fn(|i| from_fn(|j| sum((0..4).map(|k| mul(&a[i][k], &b[k][j])))))
}

impl Subject for Reference {
    fn encode(b: &Body) -> Matrix {
        let half_trace = div(&sum((0..3).map(|i| b.inertia[i][i].clone())), &2.into());
        from_fn(|i| {
            from_fn(|j| match (i, j) {
                (3, 3) => b.m.clone(),
                (3, k) | (k, 3) => b.h[k].clone(),
                _ if i == j => sub(&half_trace, &b.inertia[i][i]),
                _ => sub(&0.into(), &b.inertia[i][j]),
            })
        })
    }
    fn decode(p: &Matrix) -> Body {
        let trace = sum((0..3).map(|i| p[i][i].clone()));
        Body {
            m: p[3][3].clone(),
            h: from_fn(|i| p[3][i].clone()),
            inertia: from_fn(|i| {
                from_fn(|j| {
                    if i == j {
                        sub(&trace, &p[i][i])
                    } else {
                        sub(&0.into(), &p[i][j])
                    }
                })
            }),
        }
    }
    fn encode_float(b: &Body<f64>) -> Matrix<f64> {
        let half_trace = (0..3).map(|i| b.inertia[i][i]).sum::<f64>() * 0.5;
        from_fn(|i| {
            from_fn(|j| match (i, j) {
                (3, 3) => b.m,
                (3, k) | (k, 3) => b.h[k],
                _ if i == j => half_trace - b.inertia[i][i],
                _ => -b.inertia[i][j],
            })
        })
    }
    fn decode_float(p: &Matrix<f64>) -> Body<f64> {
        let trace = (0..3).map(|i| p[i][i]).sum::<f64>();
        Body {
            m: p[3][3],
            h: from_fn(|i| p[i][3]),
            inertia: from_fn(|i| from_fn(|j| if i == j { trace - p[i][i] } else { -p[i][j] })),
        }
    }
    fn certify(p: &Matrix) -> Result<Certificate, Failure> {
        let rows: Vec<_> = p.iter().map(|row| row.to_vec()).collect();
        let cert = match linalg::ldlt(&mut Budget::default(), &rows) {
            Ok(cert) => cert,
            // A nonzero entry below a zero pivot already rules out a
            // positive definite matrix. No scalar LDL factor exists here.
            Err(Error::ZeroPivot(pivot)) => return Err(Failure::Pivot(pivot, None)),
            Err(e) => return Err(Failure::Factorization(e)),
        };
        if let Some(pivot) = cert.signs.iter().position(|s| !s.is_gt()) {
            // KA-043 plants an otherwise positive diagonal rotational
            // inertia with a broken triangle. Checking I alone misses it.
            if frob_core::planted!(frob_algebra::planted::CATALOG, "ka-043") {
                let b = Self::decode(p);
                if (0..3).all(|i| b.inertia[i][i].sign().is_gt()) {
                    return Ok(cert);
                }
            }
            let diagonal = (0..4).all(|i| (0..4).all(|j| i == j || p[i][j].is_zero()));
            let minimum = diagonal.then(|| {
                (0..4)
                    .map(|i| p[i][i].clone())
                    .min_by(|x, y| sub(x, y).sign())
                    .unwrap()
            });
            return Err(Failure::Pivot(pivot, minimum));
        }
        Ok(cert)
    }
    fn support(p: &Matrix, ball: Option<&Ball>) -> Finding {
        let Some(ball) = ball else {
            return Finding::NoEnvelope;
        };
        // trace(Sigma_C) = trace(I_C)/2. Compute by the Schur
        // complement, independently of the moved-point test.
        let mass = &p[3][3];
        let variance = sum((0..3).map(|i| sub(&div(&p[i][i], mass), &sq(&div(&p[i][3], mass)))));
        let offset = sum((0..3).map(|i| sq(&sub(&div(&p[i][3], mass), &ball.center[i]))));
        let needed = if frob_core::planted!(frob_algebra::planted::CATALOG, "ka-045") {
            add(&add(&variance, &variance), &offset)
        } else {
            add(&variance, &offset)
        };
        let available = sq(&ball.radius);
        if frob_core::planted!(frob_algebra::planted::CATALOG, "ka-044")
            || (frob_core::planted!(frob_algebra::planted::CATALOG, "cx-021")
                && Self::certify(p).is_ok())
        {
            return Finding::Satisfied(available);
        }
        let margin = sub(&available, &needed);
        if margin.sign().is_lt() {
            Finding::Violated { needed, available }
        } else {
            Finding::Satisfied(margin)
        }
    }
    fn transport(g: &Matrix, p: &Matrix) -> Matrix {
        if frob_core::planted!(frob_algebra::planted::CATALOG, "wrong-congruence") {
            product(&product(&transpose(g), p), g)
        } else {
            product(&product(g, p), &transpose(g))
        }
    }
    fn diagonal_path(a: [f64; 4], b: [f64; 4], s: f64) -> Matrix<f64> {
        from_fn(|i| {
            from_fn(|j| {
                if i == j {
                    a[i] * (b[i] / a[i]).powf(s)
                } else {
                    0.0
                }
            })
        })
    }
}

// Do not trust the sign vector supplied by the factorizer, and do not
// recertify by calling the same factorizer. Check every triangular entry.
pub fn verifies(p: &Matrix, c: &Certificate) -> bool {
    c.lower.len() == 4
        && c.diagonal.len() == 4
        && c.signs.len() == 4
        && c.lower.iter().enumerate().all(|(i, row)| {
            row.len() == 4
                && row[i] == 1.into()
                && row[i + 1..].iter().all(Q::is_zero)
                && c.diagonal[i].sign().is_gt()
                && c.signs[i].is_gt()
        })
        && (0..4).all(|i| {
            (0..4).all(|j| {
                let entry =
                    sum((0..4).map(|k| mul(&mul(&c.lower[i][k], &c.diagonal[k]), &c.lower[j][k])));
                p[i][j] == entry
            })
        })
}

// Seeded, finite and small. Each sample includes a non-coplanar tetrahedron.
// The first four points guarantee positive mass in every affine direction.
pub struct Samples(u64);
impl Samples {
    pub fn new() -> Self {
        let seed = std::env::var("FROB_TEST_SEED")
            .map_or(0, |v| v.parse::<u64>().expect("decimal FROB_TEST_SEED"));
        Self(seed ^ 0x434f_4e45_0003_0001)
    }
    fn draw(&mut self) -> i64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        i64::from((self.0 >> 32) as u32)
    }
    pub fn points(&mut self) -> [(Q, Vec3); 8] {
        from_fn(|i| {
            (
                r(1 + self.draw() % 17, 13),
                from_fn(|j| match i {
                    0..=3 if i == j => r(1 + self.draw() % 11, 17),
                    0..=3 => 0.into(),
                    _ => r(self.draw() % 29 - 14, 19),
                }),
            )
        })
    }
    pub fn motion(&mut self, reflect: bool) -> Matrix {
        // Cayley half-angle rotations in all three coordinate planes.
        // The rational triples avoid using a floating trigonometric oracle.
        let mut g = diag(from_fn(|_| 1.into()));
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            let t = self.draw() % 9 - 4;
            let (c, s) = (r(1 - t * t, 1 + t * t), r(2 * t, 1 + t * t));
            let mut rot = diag(from_fn(|_| 1.into()));
            rot[i][i] = c.clone();
            rot[j][j] = c;
            rot[i][j] = sub(&0.into(), &s);
            rot[j][i] = s;
            g = product(&rot, &g);
        }
        if reflect {
            for x in &mut g[1][..3] {
                *x = sub(&0.into(), x)
            }
        }
        for row in &mut g[..3] {
            row[3] = r(self.draw() % 13 - 6, 7)
        }
        g
    }
}

// Direct integration of dm [x,1][x,1]^T. This never calls encode or transform.
pub fn integrate(points: &[(Q, Vec3)]) -> Matrix {
    from_fn(|i| {
        from_fn(|j| {
            sum(points.iter().map(|(m, x)| {
                let one = Q::from(1);
                mul(m, &mul(x.get(i).unwrap_or(&one), x.get(j).unwrap_or(&one)))
            }))
        })
    })
}
pub fn move_points(g: &Matrix, points: &[(Q, Vec3)]) -> Vec<(Q, Vec3)> {
    points
        .iter()
        .map(|(m, x)| {
            (
                m.clone(),
                from_fn(|i| add(&g[i][3], &sum((0..3).map(|k| mul(&g[i][k], &x[k]))))),
            )
        })
        .collect()
}

pub fn as_body(points: &[(Q, Vec3)]) -> Body {
    // Integrate the tensor of inertia directly, without subtracting traces.
    let m = sum(points.iter().map(|(m, _)| m.clone()));
    let h = from_fn(|i| sum(points.iter().map(|(m, x)| mul(m, &x[i]))));
    let inertia = from_fn(|i| {
        from_fn(|j| {
            sum(points.iter().map(|(m, x)| {
                let v = if i == j {
                    add(&sq(&x[(i + 1) % 3]), &sq(&x[(i + 2) % 3]))
                } else {
                    sub(&0.into(), &mul(&x[i], &x[j]))
                };
                mul(m, &v)
            }))
        })
    });
    Body { m, h, inertia }
}
