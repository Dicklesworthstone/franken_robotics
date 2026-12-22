//! Small analytic contact problems. The response factor acts in the two
//! eigendirections of [[3,1],[1,3]], also the rays of the unit friction wedge.
use crate::cone::{Cone, Q, Reference, add, mul, sq};
use crate::projection::Point;

pub struct Spring {
    pub mass: [f64; 2],
    pub free: [f64; 2],
    pub jac: [f64; 2],
    pub k: f64,
}

#[derive(Debug, PartialEq)]
pub enum Route {
    Reused { bound: f64 },
    Rerouted,
}

pub struct Factor {
    inverse: [f32; 2],
}

impl Factor {
    pub fn new() -> Self {
        Self {
            inverse: [1. / 4., 1. / 2.],
        }
    }
}

pub trait Model: Cone {
    fn hessian(mass: [i64; 2], jac: [i64; 2], stiffness: Q) -> Vec<Vec<Q>>;
    fn gradient(s: &Spring, v: [f64; 2]) -> [f64; 2];
    fn response(factor: &Factor, rhs: [f32; 2]) -> ([f32; 2], Route);
    fn traction_squared(trial: [Q; 2], limit: &Q) -> Q;
    fn impulse(v: Point, mu: f64, normal_only: bool) -> Point;
}

impl Model for Reference {
    fn hessian(mass: [i64; 2], jac: [i64; 2], stiffness: Q) -> Vec<Vec<Q>> {
        let k = if frob_core::planted!(frob_algebra::planted::CATALOG, "negative-curvature") {
            mul(&(-1).into(), &stiffness)
        } else {
            stiffness
        };
        (0..2)
            .map(|i| {
                (0..2)
                    .map(|j| {
                        let m = if i == j { mass[i] } else { 0 };
                        add(&m.into(), &mul(&k, &(jac[i] * jac[j]).into()))
                    })
                    .collect()
            })
            .collect()
    }

    fn gradient(s: &Spring, v: [f64; 2]) -> [f64; 2] {
        let u = s.jac[0] * v[0] + s.jac[1] * v[1];
        std::array::from_fn(|i| {
            let g = s.mass[i] * (v[i] - s.free[i]) + s.jac[i] * s.k * u.min(0.);
            if frob_core::planted!(frob_algebra::planted::CATALOG, "wrong-gradient") {
                g / 10.
            } else {
                g
            }
        })
    }

    fn response(factor: &Factor, [b, c]: [f32; 2]) -> ([f32; 2], Route) {
        // The base contact sticks. Touching either face (including the
        // origin) invalidates the interior linearization. Solve the full
        // constrained problem on both rays when the guard trips.
        if b <= c.abs() && !frob_core::planted!(frob_algebra::planted::CATALOG, "ka-057") {
            let plus = (b + c).max(0.) / 8.;
            let minus = (b - c).max(0.) / 4.;
            return ([plus + minus, plus - minus], Route::Rerouted);
        }
        let plus = (b + c) * factor.inverse[0];
        let minus = (b - c) * factor.inverse[1];
        let x = (plus + minus) / 2.;
        let y = (plus - minus) / 2.;
        // Explicit binary32 residual. Bound its roundoff in binary64.
        let r = f64::from(b - (3. * x + y)).hypot(f64::from(c - (x + 3. * y)));
        let [ax, ay, ab, ac] = [x, y, b, c].map(|z| f64::from(z.abs()));
        let u = f64::from(f32::EPSILON) / 2.;
        let rho = 3. * u / (1. - 3. * u) * (3. * ax + ay + ab).hypot(ax + 3. * ay + ac);
        (
            [x, y],
            Route::Reused {
                bound: (r + rho) / 2.,
            },
        )
    }

    fn traction_squared([x, y]: [Q; 2], limit: &Q) -> Q {
        // With the normal impulse fixed, clamp the tangent to a disk.
        // Work in squared lengths so diagonal slip needs no irrational root.
        assert!(limit.sign().is_ge());
        let cap = sq(limit);
        if frob_core::planted!(frob_algebra::planted::CATALOG, "ka-055")
            || frob_core::planted!(frob_algebra::planted::CATALOG, "cx-026")
        {
            add(&sq(&x).min(cap.clone()), &sq(&y).min(cap))
        } else {
            add(&sq(&x), &sq(&y)).min(cap)
        }
    }

    fn impulse(v: Point, mu: f64, normal_only: bool) -> Point {
        let p = if normal_only {
            [(-v[0]).max(0.), 0., 0.]
        } else {
            Self::project_float(v.map(|x| -x), mu)
        };
        if frob_core::planted!(frob_algebra::planted::CATALOG, "wrong-impulse") {
            p.map(|x| -x)
        } else {
            p
        }
    }
}
