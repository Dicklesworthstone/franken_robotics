//! KA-065. Zero-momentum motion of three uniform unit links in the plane.
//! Compare the ordered product in the middle-link frame with a surface
//! integral, and independently reconstruct translation in the COM frame.
use super::{Ctx, Outcome, TAU, d1, residual};

#[derive(Clone, Copy, Default)]
struct Point(f64, f64);

impl Point {
    fn plus(self, b: Self) -> Self {
        Self(self.0 + b.0, self.1 + b.1)
    }
    fn scale(self, a: f64) -> Self {
        Self(self.0 * a, self.1 * a)
    }
    fn minus(self, b: Self) -> Self {
        self.plus(b.scale(-1.))
    }
    fn dot(self, b: Self) -> f64 {
        self.0 * b.0 + self.1 * b.1
    }
    fn perp(self) -> Self {
        Self(-self.1, self.0)
    }
    fn cross(self, b: Self) -> f64 {
        self.perp().dot(b)
    }
    fn rotate(self, angle: f64) -> Self {
        let (s, c) = angle.sin_cos();
        self.scale(c).plus(self.perp().scale(s))
    }
    fn norm(self) -> f64 {
        self.0.hypot(self.1)
    }
}

#[derive(Clone, Copy, Default)]
struct Motion {
    angle: f64,
    offset: Point,
}

impl Motion {
    fn compose(self, other: Self) -> Self {
        Self {
            angle: self.angle + other.angle,
            offset: self.offset.plus(other.offset.rotate(self.angle)),
        }
    }

    // Exponential of a body-frame increment, stable even at zero turn.
    fn exp(self) -> Self {
        let (x, y) = d1::constant_twist_chord(1., self.angle, 1., 0.);
        Self {
            angle: self.angle,
            offset: self.offset.scale(x).plus(self.offset.perp().scale(y)),
        }
    }

    fn difference(self, other: Self) -> f64 {
        (self.angle - other.angle).hypot(self.offset.minus(other.offset).norm())
    }
}

struct Connection {
    center: Point,
    first: Motion,
    second: Motion,
    curvature: Motion,
    bracket: Point,
}

fn geometry(a: f64, b: f64) -> Connection {
    // Relative link angles (-a,0,b). The middle center is the origin.
    let (sa, ca) = a.sin_cos();
    let (sb, cb) = b.sin_cos();
    let l = Point(-1. - ca, sa).scale(0.5);
    let r = Point(1. + cb, sb).scale(0.5);
    let dl = Point(sa, ca).scale(0.5);
    let dr = Point(-sb, cb).scale(0.5);
    let center = l.plus(r).scale(1. / 3.);
    // Eliminate linear momentum first. Sum of the three spin inertias
    // is 3/12. The parallel-axis correction shifts the origin to the COM.
    let inertia = 0.25 + l.dot(l) + r.dot(r) - 3. * center.dot(center);
    let p = (l.minus(center).cross(dl) - 1. / 12.) / inertia;
    let q = (r.minus(center).cross(dr) + 1. / 12.) / inertia;
    let column = |angle, dp: Point| Motion {
        angle,
        offset: dp.scale(1. / 3.).minus(center.perp().scale(angle)),
    };
    let first = column(p, dl);
    let second = column(q, dr);
    let bracket = second
        .offset
        .perp()
        .scale(p)
        .minus(first.offset.perp().scale(q));
    // Differentiate the two angular couplings by the quotient rule.
    // In curl(A_translation) the derivatives of the moving COM contribute
    // precisely [A1,A2], which cancels in D A = curl A - [A1,A2].
    let curl = (-2. * dl.cross(dr) / 3. - 2. * q * l.minus(center).dot(dl)
        + 2. * p * r.minus(center).dot(dr))
        / inertia;
    let curvature = Motion {
        angle: curl,
        offset: center.perp().scale(-curl),
    };
    Connection {
        center,
        first,
        second,
        curvature,
        bracket,
    }
}

fn path(radius: f64, turns: i32, warped: bool) -> Motion {
    let steps = 1024 * turns.abs();
    let rate = if warped { 2. } else { 1. };
    let dt = TAU * f64::from(turns) / (rate * f64::from(steps));
    let sample = |time: f64| {
        let t = time * dt * rate;
        let (phase, speed) = if warped {
            (t + 0.25 * t.sin(), rate * (1. + 0.25 * t.cos()))
        } else {
            (t, rate)
        };
        let (s, c) = phase.sin_cos();
        let g = geometry(0.5 + radius * c, 0.5 + radius * s);
        let da = -radius * s * speed * dt;
        let db = radius * c * speed * dt;
        Motion {
            angle: -da * g.first.angle - db * g.second.angle,
            offset: g.first.offset.scale(-da).plus(g.second.offset.scale(-db)),
        }
    };
    // Fourth-order commutator-free Magnus step. Two Gauss nodes and
    // two ordered exponentials retain the translation from the bracket.
    let h = 3_f64.sqrt() / 6.;
    let mut pose = Motion::default();
    for i in 0..steps {
        let mid = f64::from(i) + 0.5;
        let a = sample(mid - h);
        let b = sample(mid + h);
        for shift in [h, -h] {
            let (u, v) = (0.25 + shift, 0.25 - shift);
            let step = Motion {
                angle: u * a.angle + v * b.angle,
                offset: a.offset.scale(u).plus(b.offset.scale(v)),
            };
            pose = pose.compose(step.exp());
        }
    }
    pose
}

fn surface(radius: f64) -> (Motion, Motion) {
    // Periodic trapezoid in angle, composite Simpson in radius, including
    // the polar Jacobian. The wrong sign adds twice the same bracket.
    let mut area = Motion::default();
    let mut bracket = Point::default();
    let dr = radius / 128.;
    for j in 0..=128 {
        let r = dr * f64::from(j);
        let w = match j {
            0 | 128 => 1.,
            _ if j % 2 == 0 => 2.,
            _ => 4.,
        };
        let weight = -w * dr * r * TAU / (3. * 64.);
        for i in 0..64 {
            let (s, c) = (f64::from(i) * TAU / 64.).sin_cos();
            let g = geometry(0.5 + r * c, 0.5 + r * s);
            area.angle += weight * g.curvature.angle;
            area.offset = area.offset.plus(g.curvature.offset.scale(weight));
            bracket = bracket.plus(g.bracket.scale(weight));
        }
    }
    let mutant = Motion {
        offset: area.offset.plus(bracket.scale(2.)),
        ..area
    };
    (area.exp(), mutant.exp())
}

pub(super) fn holonomy(_: &mut Ctx) -> Outcome {
    let mut worst: f64 = 0.;
    let mut errors = Vec::new();
    let mut breakdown = None;
    for radius in [0.05, 0.1, 0.2, 0.4, 0.8] {
        let direct = path(radius, 1, false);
        let (prediction, mutant) = surface(radius);
        let center = geometry(0.5 + radius, 0.5).center;
        let com = Motion {
            angle: prediction.angle,
            offset: center.minus(center.rotate(prediction.angle)),
        };
        let rotation_error = (prediction.angle / direct.angle - 1.).abs();
        let translation = direct.offset.norm();
        let error = prediction.offset.minus(direct.offset).norm() / translation;
        let wrong = mutant.offset.minus(direct.offset).norm() / translation;
        if !rotation_error.is_finite() || !error.is_finite() || !wrong.is_finite() || wrong <= 1. {
            return Outcome::fail(format!(
                "radius={radius} rotation={rotation_error} translation={error} mutant={wrong}"
            ));
        }
        for (law, defect) in [
            ("COM chart", direct.difference(com)),
            (
                "reversal",
                direct
                    .compose(path(radius, -1, false))
                    .difference(Motion::default()),
            ),
            (
                "doubling",
                direct.compose(direct).difference(path(radius, 2, false)),
            ),
            ("speed", direct.difference(path(radius, 1, true))),
        ] {
            if !defect.is_finite() || defect > 1e-9 {
                return Outcome::fail(format!("{law} radius={radius} defect={defect:e}"));
            }
        }
        worst = worst.max(rotation_error);
        errors.push(error);
        if error > 0.25 && breakdown.is_none() {
            breakdown = Some(radius);
        }
    }
    if errors[0] > 0.1
        || errors[1] > 0.2
        || errors[..3]
            .windows(2)
            .any(|e| !(1.5..=3.).contains(&(e[1] / e[0])))
    {
        return Outcome::fail(format!("wrong translation convergence {errors:?}"));
    }
    residual(
        &format!("Stokes rotation, translation error above 25% at {breakdown:?} rad"),
        worst,
        "relative",
        1e-9,
    )
}
