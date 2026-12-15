//! Shared exact Cayley oracle and rotation stream for C-05, G0 and G1.
use frob_lie::{LieError, LieGroup, Se3, So3, So3Tangent, Twist, Vec3, cay_step};
use std::ops::{Add, Div, Mul, Neg, Sub};

type V = [i128; 3];
fn dot(a: V, b: V) -> i128 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}
pub fn cross([a, b, c]: V, [x, y, z]: V) -> V {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}

#[derive(Debug)]
pub struct Exact {
    pub r: [V; 3],
    pub p: V,
    pub d: i128,
}

impl Exact {
    pub fn proper(&self) -> bool {
        let [a, b, c] = self.r;
        let d2 = self.d * self.d;
        self.r.iter().enumerate().all(|(i, &x)| {
            self.r
                .iter()
                .enumerate()
                .all(|(j, &y)| dot(x, y) == if i == j { d2 } else { 0 })
        }) && dot(a, cross(b, c)) == d2 * self.d
    }

    pub fn translation(&self, w: V, n: i128, v: V) -> bool {
        let skew = cross(w, self.p);
        (0..3).all(|i| n * self.p[i] - skew[i] == n * self.d * v[i])
    }
}

// w/n is HALF the rotation vector. All input coordinates and n are
// bounded by 16. Even det(r) uses fewer than 40 magnitude bits.
pub fn exact([x, y, z]: V, n: i128, v: V) -> Exact {
    let w = [x, y, z];
    let d = n * n + dot(w, w);
    let skew = cross(w, v);
    Exact {
        r: [
            [
                d - 2 * (y * y + z * z),
                2 * (x * y - n * z),
                2 * (x * z + n * y),
            ],
            [
                2 * (x * y + n * z),
                d - 2 * (x * x + z * z),
                2 * (y * z - n * x),
            ],
            [
                2 * (x * z - n * y),
                2 * (y * z + n * x),
                d - 2 * (x * x + y * y),
            ],
        ],
        p: std::array::from_fn(|i| n * n * v[i] + n * skew[i] + w[i] * dot(w, v)),
        d,
    }
}

pub fn norm_product([a, b, c, d]: [i128; 4], [w, x, y, z]: [i128; 4]) -> bool {
    // Clear both rational quaternion denominators before comparing norms.
    let product = [
        a * w - b * x - c * y - d * z,
        a * x + b * w + c * z - d * y,
        a * y - b * z + c * w + d * x,
        a * z + b * y - c * x + d * w,
    ];
    let norm2 = |q: [i128; 4]| q.into_iter().map(|t| t * t).sum::<i128>();
    norm2(product) == norm2([a, b, c, d]) * norm2([w, x, y, z])
}

pub fn samples(seed: u64) -> impl Iterator<Item = (V, i128, V)> {
    let mut state = seed;
    let mut draw = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        i128::from((state >> 32) % 31) - 15
    };
    (0..1000).map(move |_| {
        (
            [draw(), draw(), draw()],
            1 + draw().abs(),
            [draw(), draw(), draw()],
        )
    })
}

pub trait Retraction {
    fn apply(w: V, n: i128, v: V) -> ([[f64; 3]; 3], [f64; 3]);
}

pub struct Rational;
pub struct Host;
impl Retraction for Rational {
    fn apply(w: V, n: i128, v: V) -> ([[f64; 3]; 3], [f64; 3]) {
        let x = exact(w, n, v);
        let scale = |a: i128| a as f64 / x.d as f64;
        (x.r.map(|row| row.map(scale)), x.p.map(scale))
    }
}
impl Retraction for Host {
    fn apply(w: V, n: i128, v: V) -> ([[f64; 3]; 3], [f64; 3]) {
        let [x, y, z] = w.map(|a| 2. * a as f64 / n as f64);
        let [a, b, c] = v.map(|t| t as f64);
        let g = <Se3 as LieGroup>::cay(Twist::new(Vec3::new(x, y, z), Vec3::new(a, b, c)))
            .expect("finite rational Cayley sample");
        let rotation = g.rotation();
        let q = rotation.as_quat();
        let t = g.translation();
        (
            frob_lie::reference::quat_to_mat3([q.w, q.x, q.y, q.z]),
            [t.x, t.y, t.z],
        )
    }
}

pub fn compare<T: Retraction>(w: V, n: i128, v: V) -> bool {
    let (r, p) = Rational::apply(w, n, v);
    let (a, b) = T::apply(w, n, v);
    let scale = v.into_iter().map(i128::abs).max().unwrap_or(0).max(1) as f64;
    a.into_iter()
        .flatten()
        .zip(r.into_iter().flatten())
        .all(|(x, y)| (x - y).abs() <= 64. * f64::EPSILON)
        && b.into_iter()
            .zip(p)
            .all(|(x, y)| (x - y).abs() <= 64. * f64::EPSILON * scale)
}

// Compare the state *before* projection: normalizing (1,w/2) at identity
// can conceal the additive defect completely.
pub fn pre_projection(angle: f64, additive: bool) -> f64 {
    let q = if additive {
        [1., 0., 0., angle / 2.]
    } else {
        frob_lie::reference::so3_cay([0., 0., angle])
    };
    (q.into_iter().map(|v| v * v).sum::<f64>() - 1.).abs()
}

pub fn planar_angle(as_exponential: bool) -> f64 {
    if as_exponential {
        0.2
    } else {
        let c = exact([0, 0, 1], 10, [0; 3]);
        (c.r[1][0] as f64).atan2(c.r[0][0] as f64)
    }
}

pub fn refused_substeps(angle: f64) -> Option<u64> {
    let w = So3Tangent::new(Vec3::new(0., 0., angle));
    match cay_step(So3::identity(), w, 1.) {
        Err(e @ LieError::CayleyBound(bound))
            if e.refusal_code() == Some("FROB-REF-212")
                && bound.omega == [0., 0., angle]
                && bound.step_seconds == 1.
                && bound.substep_seconds == 1. / bound.substeps as f64
                && cay_step(So3::identity(), w, bound.substep_seconds).is_ok() =>
        {
            Some(bound.substeps)
        }
        _ => None,
    }
}

#[derive(Debug)]
pub struct Residual {
    pub peak_ulp: f64,
    pub free_ratio: f64,
}

pub fn membership(single: bool, project: bool, seed: u64) -> Result<Residual, String> {
    if single {
        stream(
            |x| x as f32,
            f32::sqrt,
            f64::from(f32::EPSILON),
            project,
            seed,
        )
    } else {
        stream(|x| x, f64::sqrt, f64::EPSILON, project, seed)
    }
}

fn stream<T>(
    cast: fn(f64) -> T,
    sqrt: fn(T) -> T,
    eps: f64,
    project: bool,
    mut seed: u64,
) -> Result<Residual, String>
where
    T: Copy
        + std::fmt::Debug
        + Into<f64>
        + Add<Output = T>
        + Sub<Output = T>
        + Mul<Output = T>
        + Div<Output = T>
        + Neg<Output = T>,
{
    let one = cast(1.);
    let mut draw = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        cast(((seed >> 40) as f64 - 8_388_608.) / 268_435_456.)
    };
    let norm = |[a, b, c, d]: [T; 4]| (a * a + b * b) + (c * c + d * d);
    let mut q = [one, cast(0.), cast(0.), cast(0.)];
    let mut free = q;
    let mut peak_ulp: f64 = 0.;
    let mut free_ratio: f64 = 0.;
    let mut checkpoint = 1000;
    for step in 1..=10_000_000 {
        let [x, y, z] = [draw(), draw(), draw()];
        let increment = [x, y, z];
        let s = x * x + y * y + z * z;
        let n = sqrt(one + s);
        // Form c-1 without cancellation or rounding c.w to nearly one.
        // Accumulating q + q*(c-1) also avoids multiplying q by a
        // systematically rounded scalar ten million times.
        let t = -s / (n * (one + n));
        let [x, y, z] = [x / n, y / n, z / n];
        let advance = |[a, b, c, d]: [T; 4]| {
            [
                a + (a * t - b * x - c * y - d * z),
                b + (a * x + b * t + c * z - d * y),
                c + (a * y - b * z + c * t + d * x),
                d + (a * z + b * y - c * x + d * t),
            ]
        };
        free = advance(free);
        let before = q;
        q = advance(q);
        // A norm check alone would accept a stationary or reversed pose.
        // Check the increment against the library's Hamilton product.
        if step <= 1000 || step == checkpoint {
            let w = increment.map(|v| 2. * Into::<f64>::into(v));
            let expected = frob_lie::reference::quat_mul(
                before.map(Into::<f64>::into),
                frob_lie::reference::so3_cay(w),
            );
            if q.into_iter()
                .zip(expected)
                .any(|(a, b)| (Into::<f64>::into(a) - b).abs() > 16. * eps)
            {
                return Err(format!(
                    "Cayley product step={step} q={q:?} expected={expected:?}"
                ));
            }
        }
        if project {
            let len = sqrt(norm(q));
            q = q.map(|v| v / len);
        }
        let squared: f64 = norm(q).into();
        let ulp = (squared - 1.).abs() / eps;
        if !ulp.is_finite() || ulp > 4. {
            return Err(format!("projection step={step} q={q:?} ulp={ulp}"));
        }
        peak_ulp = peak_ulp.max(ulp);
        if step == checkpoint {
            let squared: f64 = norm(free).into();
            let ratio = (squared - 1.).abs() / (4. * eps * f64::from(step).sqrt());
            if !ratio.is_finite() || ratio > 1. {
                return Err(format!("unprojected step={step} q={free:?} ratio={ratio}"));
            }
            free_ratio = free_ratio.max(ratio);
            checkpoint *= 10;
        }
    }
    Ok(Residual {
        peak_ulp,
        free_ratio,
    })
}
