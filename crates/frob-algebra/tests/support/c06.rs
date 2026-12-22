//! Exact spin factor and Euclidean projection with a rational norm witness.
use crate::projection::Point;
use frob_core::exact::Budget;
pub use frob_core::exact::Rational as Q;

pub type Vector = [Q; 3];

pub fn q(n: i64, d: i64) -> Q {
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
pub fn norm2(x: &Vector) -> Q {
    add(&sq(&x[1]), &sq(&x[2]))
}
pub fn dot(x: &Vector, y: &Vector) -> Q {
    x.iter()
        .zip(y)
        .fold(0.into(), |s, (a, b)| add(&s, &mul(a, b)))
}
pub fn in_cone(p: &Vector, mu: &Q) -> bool {
    !p[0].sign().is_lt() && norm2(p) <= sq(&mul(mu, &p[0]))
}

pub trait Cone {
    fn project(x: &Vector, r: &Q, mu: &Q) -> Vector;
    fn project_float(x: Point, mu: f64) -> Point;
    fn dual(mu: &Q) -> Q;
    fn jordan(x: &Vector, y: &Vector) -> Vector;
}

pub struct Reference;

impl Cone for Reference {
    fn project(x: &Vector, r: &Q, mu: &Q) -> Vector {
        assert!(mu.sign().is_gt() && !r.sign().is_lt() && sq(r) == norm2(x));
        if r <= &mul(mu, &x[0]) {
            return x.clone();
        }
        if frob_core::planted!(frob_algebra::planted::CATALOG, "ka-056") {
            return [div(r, mu), x[1].clone(), x[2].clone()];
        }
        let numerator = add(&x[0], &mul(mu, r));
        if !numerator.sign().is_gt() {
            return [0, 0, 0].map(Q::from);
        }
        let s = div(&numerator, &add(&1.into(), &sq(mu)));
        let scale = div(&mul(mu, &s), r);
        [s, mul(&scale, &x[1]), mul(&scale, &x[2])]
    }

    fn project_float([n, a, b]: Point, mu: f64) -> Point {
        let r = a.hypot(b);
        let p = if r <= mu * n {
            [n, a, b]
        } else if mu * r <= -n {
            [0.; 3]
        } else {
            let s = (n + mu * r) / (1. + mu * mu);
            let scale = mu * s / r;
            [s, scale * a, scale * b]
        };
        if frob_core::planted!(frob_algebra::planted::CATALOG, "non-idempotent") {
            p.map(|v| v * 0.5)
        } else {
            p
        }
    }

    fn dual(mu: &Q) -> Q {
        if frob_core::planted!(frob_algebra::planted::CATALOG, "wrong-dual") {
            return mu.clone();
        }
        div(&1.into(), mu)
    }

    fn jordan(x: &Vector, y: &Vector) -> Vector {
        let tangent = |k: usize| add(&mul(&x[0], &y[k]), &mul(&y[0], &x[k]));
        let scalar = if frob_core::planted!(frob_algebra::planted::CATALOG, "wrong-jordan") {
            mul(&x[0], &y[0])
        } else {
            dot(x, y)
        };
        [scalar, tangent(1), tangent(2)]
    }
}
