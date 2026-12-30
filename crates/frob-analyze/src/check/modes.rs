//! How a robot falls when nothing controls it (RC2-13, finding f).
//!
//! The rest pose on flat ground, linearised: wheels roll and hardly slip, feet stick, and joints that carry no
//! wheel are held. What is left free moves by `M a = -K q`. A negative eigenvalue is a direction in which the
//! robot falls, faster and faster, with the time constant `1 / sqrt(-lambda)`.
use super::lp::Failure;
use super::rolling::{SLIP, treads};
use super::statics::{NARROW_M, cross, dot};
use frob_core::mechanism::{Effort, Mechanism, Motion, Support};
use frob_core::model::{Point, add, sub};

/// Step of the second differences, in radians and in metres.
const STEP: f64 = 1e-3;
/// A drive whose wheel moves less than this part of the fall cannot push against it.
const REACHES: f64 = 1e-2;

/// A direction in which the robot falls.
#[derive(Debug, Clone, PartialEq)]
pub struct Fall {
    pub time_constant_s: f64,
    /// Joints with a drive that can push along it.
    pub drives: Vec<usize>,
}

/// One free coordinate: six for the body, then one per wheel joint.
#[derive(Clone, Copy)]
enum Free {
    Shift(usize),
    Tilt(usize),
    Wheel(usize),
}

type Matrix = Vec<Vec<f64>>;

fn turn_about(axis: Point, angle: f64, p: Point) -> Point {
    let (s, c) = angle.sin_cos();
    let (along, side) = (dot(axis, p) * (1. - c), cross(axis, p));
    std::array::from_fn(|i| p[i] * c + side[i] * s + axis[i] * along)
}

struct Pose<'a> {
    m: &'a Mechanism,
    free: Vec<Free>,
    origin: Point,
}

impl Pose<'_> {
    /// Where a point fixed to `link` goes when the coordinates take these small values: first the wheel's own
    /// turn, then the body's tilt about the origin, then its shift.
    fn moved(&self, q: &[f64], link: usize, p: Point) -> Point {
        let mut p = p;
        for (f, &by) in self.free.iter().zip(q) {
            if let Free::Wheel(j) = *f
                && self.m.carries(j, link)
                && let Motion::Turn { axis, at } = self.m.links[j].motion
            {
                p = add(at, turn_about(axis, by, sub(p, at)));
            }
        }
        let mut tilt = [0.; 3];
        let mut shift = [0.; 3];
        for (f, &by) in self.free.iter().zip(q) {
            match *f {
                Free::Tilt(k) => tilt[k] = by,
                Free::Shift(k) => shift[k] = by,
                Free::Wheel(_) => {}
            }
        }
        let angle = dot(tilt, tilt).sqrt();
        let from = sub(p, self.origin);
        let turned = if angle > 0. {
            turn_about(tilt.map(|x| x / angle), angle, from)
        } else {
            from
        };
        add(add(self.origin, turned), shift)
    }

    /// Velocity of the point and spin of its link for a unit rate of one coordinate.
    fn rate(&self, f: Free, link: usize, p: Point) -> (Point, Point) {
        let unit = |k: usize| -> Point { std::array::from_fn(|i| f64::from(u8::from(i == k))) };
        match f {
            Free::Shift(k) => (unit(k), [0.; 3]),
            Free::Tilt(k) => (cross(unit(k), sub(p, self.origin)), unit(k)),
            Free::Wheel(j) => match self.m.links[j].motion {
                Motion::Turn { axis, at } if self.m.carries(j, link) => {
                    (cross(axis, sub(p, at)), axis)
                }
                _ => ([0.; 3], [0.; 3]),
            },
        }
    }
}

/// `None` where the robot stands by itself. The slowest-growing falls are left out: a time constant above a
/// minute is a robot that rolls or drifts and does not fall.
pub fn falls(m: &Mechanism, gravity_m_s2: f64) -> Result<Vec<Fall>, Failure> {
    let treads = treads(m);
    let mut wheels: Vec<usize> = treads.iter().flat_map(|t| t.joints.clone()).collect();
    wheels.sort_unstable();
    wheels.dedup();
    let mut free: Vec<Free> = (0..3)
        .map(Free::Shift)
        .chain((0..3).map(Free::Tilt))
        .collect();
    free.extend(wheels.iter().map(|&j| Free::Wheel(j)));
    let pose = Pose {
        m,
        free,
        origin: m.center(),
    };
    let n = pose.free.len();

    // Every coordinate counts by how far it moves a point of the robot that touches the floor, in metres.
    let far = |s: &Support| {
        let d = sub(s.at, pose.origin);
        dot(d, d).sqrt()
    };
    let reach = m.supports.iter().map(far).fold(1e-3, f64::max);
    let size: Vec<f64> = pose
        .free
        .iter()
        .map(|f| match *f {
            Free::Shift(_) => 1.,
            Free::Tilt(_) => 1. / reach,
            Free::Wheel(j) => {
                let of = treads.iter().find(|t| t.joints.contains(&j));
                1. / of.map_or(reach, |t| t.radius)
            }
        })
        .collect();
    // The points where the floor holds the robot do not move. A wheel's hub keeps its height, whatever the wheel's own
    // turn does to a point on its rim, and its tread moves neither along nor across, but for a little slip.
    let mut held: Matrix = Vec::new();
    for s in &m.supports {
        let own = treads
            .iter()
            .find(|t| t.link == s.link && s.wheel_radius_m.is_some());
        let rates: Vec<Point> = pose
            .free
            .iter()
            .zip(&size)
            .map(|(&f, by)| match f {
                Free::Wheel(j) if own.is_some_and(|t| t.joints.contains(&j)) => [0.; 3],
                _ => pose.rate(f, s.link, s.at).0.map(|x| x * by),
            })
            .collect();
        let first = if own.is_some() { 2 } else { 0 };
        for k in first..3 {
            held.push(rates.iter().map(|r| r[k]).collect());
        }
    }
    let mut rolls: Matrix = Vec::new();
    for t in &treads {
        let rate = |(&f, by): (&Free, &f64)| pose.rate(f, t.link, t.at).0.map(|x| x * by);
        let rates: Vec<Point> = pose.free.iter().zip(&size).map(rate).collect();
        for k in 0..2 {
            rolls.push(rates.iter().map(|r| r[k]).collect());
        }
    }
    // Two rows that differ by less than a narrow support does say the same.
    let ways: Matrix = null_space(&[(held, NARROW_M / 2. / reach), (rolls, SLIP)], n)
        .into_iter()
        .map(|v| v.iter().zip(&size).map(|(x, by)| x * by).collect())
        .collect();
    if ways.is_empty() {
        return Ok(Vec::new());
    }

    // Mass matrix from every link's velocity and spin.
    let mut mass = vec![vec![0.; n]; n];
    for (l, link) in m.links.iter().enumerate() {
        let rates: Vec<(Point, Point)> = pose
            .free
            .iter()
            .map(|&f| pose.rate(f, l, link.center))
            .collect();
        let [xx, yy, zz, xy, xz, yz] = link.inertia;
        let spin = |w: Point| -> Point {
            [
                xx * w[0] + xy * w[1] + xz * w[2],
                xy * w[0] + yy * w[1] + yz * w[2],
                xz * w[0] + yz * w[1] + zz * w[2],
            ]
        };
        for (i, a) in rates.iter().enumerate() {
            for (j, b) in rates.iter().enumerate() {
                mass[i][j] += link.mass_kg * dot(a.0, b.0) + dot(a.1, spin(b.1));
            }
        }
    }
    for (i, f) in pose.free.iter().enumerate() {
        if let Free::Wheel(j) = *f {
            mass[i][i] += m.links[j].rotor;
        }
    }

    // Upward forces of the floor at rest. With several feet they are not unique, and any set that balances the
    // robot will do: along the free ways the floor's points do not move apart.
    let forces = upward(m)?;
    // Energy of a small displacement: the weight's, less what the floor's forces do because a point that is
    // held to first order moves to second order. A wheel's hub keeps its height, so there the hub counts.
    let energy = |q: &[f64]| -> f64 {
        let weight: f64 = m
            .links
            .iter()
            .enumerate()
            .map(|(l, k)| k.mass_kg * (pose.moved(q, l, k.center)[2] - k.center[2]))
            .sum::<f64>()
            * gravity_m_s2;
        let floor: f64 = m
            .supports
            .iter()
            .zip(&forces)
            .map(|(s, f)| {
                let at = match s.wheel_radius_m {
                    Some(r) => add(s.at, [0., 0., r]),
                    None => s.at,
                };
                f * m.mass_kg() * gravity_m_s2 * (pose.moved(q, s.link, at)[2] - at[2])
            })
            .sum();
        weight - floor
    };
    let along = |a: &[f64], x: f64, b: &[f64], y: f64| -> Vec<f64> {
        a.iter().zip(b).map(|(a, b)| x * a + y * b).collect()
    };
    let k = ways.len();
    let mut stiff = vec![vec![0.; k]; k];
    let mut heavy = vec![vec![0.; k]; k];
    for i in 0..k {
        for j in 0..k {
            let at = |x: f64, y: f64| energy(&along(&ways[i], x * STEP, &ways[j], y * STEP));
            stiff[i][j] =
                (at(1., 1.) - at(1., -1.) - at(-1., 1.) + at(-1., -1.)) / (4. * STEP * STEP);
            heavy[i][j] = (0..n)
                .map(|a| ways[i][a] * (0..n).map(|b| mass[a][b] * ways[j][b]).sum::<f64>())
                .sum();
        }
    }
    let mut out = Vec::new();
    for (value, shape) in eigen(&stiff, &heavy)? {
        if value > -1. / 3600. {
            continue;
        }
        // In M-weighted coordinates a push reaches this way if it does work along it.
        let motion: Vec<f64> = (0..n)
            .map(|a| (0..k).map(|i| shape[i] * ways[i][a]).sum())
            .collect();
        let moved: Vec<f64> = motion
            .iter()
            .zip(&size)
            .map(|(v, by)| v.abs() / by)
            .collect();
        let largest = moved.iter().copied().fold(0., f64::max);
        out.push(Fall {
            time_constant_s: (-value).sqrt().recip(),
            drives: pose
                .free
                .iter()
                .zip(&moved)
                .filter_map(|(f, v)| match *f {
                    Free::Wheel(j)
                        if *v > REACHES * largest && m.links[j].effort != Effort::Passive =>
                    {
                        Some(j)
                    }
                    _ => None,
                })
                .collect(),
        });
    }
    out.sort_by(|a, b| a.time_constant_s.total_cmp(&b.time_constant_s));
    Ok(out)
}

/// Shares of the weight on the supports, none negative, that carry it with the smallest largest share.
fn upward(m: &Mechanism) -> Result<Vec<f64>, Failure> {
    use super::lp::{Solution, minimise};
    let n = m.supports.len();
    let c = m.center();
    let reach = m
        .supports
        .iter()
        .map(|s| (s.at[0] - c[0]).hypot(s.at[1] - c[1]))
        .fold(1e-3, f64::max);
    // Unknowns: the forces, the largest one, one slack each, and both signs of what is left of each moment.
    let width = 2 * n + 1 + 4;
    let mut rows = vec![vec![0.; width]; 3 + n];
    for (i, s) in m.supports.iter().enumerate() {
        rows[0][i] = 1.;
        rows[1][i] = (s.at[0] - c[0]) / reach;
        rows[2][i] = (s.at[1] - c[1]) / reach;
        rows[3 + i][i] = 1.;
        rows[3 + i][n] = -1.;
        rows[3 + i][n + 1 + i] = 1.;
    }
    let mut cost = vec![0.; width];
    cost[n] = 1.;
    for (k, row) in [(0, 1), (1, 2)] {
        rows[row][2 * n + 1 + 2 * k] = 1.;
        rows[row][2 * n + 2 + 2 * k] = -1.;
        cost[2 * n + 1 + 2 * k] = 1e3;
        cost[2 * n + 2 + 2 * k] = 1e3;
    }
    let mut rhs = vec![0.; 3 + n];
    rhs[0] = 1.;
    match minimise(&cost, &rows, &rhs)? {
        Solution::Optimal { x, .. } => Ok(x[..n].to_vec()),
        Solution::Infeasible { .. } => Err(Failure::Shape),
    }
}

/// Vectors that every row maps to zero, orthonormal, by Gram and Schmidt from the unit vectors. Each set of rows comes with
/// the part of a row that must be new for it to count.
fn null_space(sets: &[(Matrix, f64)], n: usize) -> Matrix {
    let minus = |v: &mut Vec<f64>, by: &[f64]| {
        let part: f64 = v.iter().zip(by).map(|(a, b)| a * b).sum();
        for (a, b) in v.iter_mut().zip(by) {
            *a -= part * b;
        }
    };
    let unit = |mut v: Vec<f64>, base: &Matrix, least: f64| -> Option<Vec<f64>> {
        let before = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        for _ in 0..2 {
            for b in base {
                minus(&mut v, b);
            }
        }
        let long = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        (before > 0. && long > least * before).then(|| v.iter().map(|x| x / long).collect())
    };
    let mut base: Matrix = Vec::new();
    for (rows, least) in sets {
        for r in rows {
            if let Some(v) = unit(r.clone(), &base, *least) {
                base.push(v);
            }
        }
    }
    let taken = base.len();
    for i in 0..n {
        let mut e = vec![0.; n];
        e[i] = 1.;
        if let Some(v) = unit(e, &base, 1e-7) {
            base.push(v);
        }
    }
    base.split_off(taken)
}

/// Values and shapes of `K x = lambda M x` for symmetric K and positive M: Cholesky, then Jacobi.
fn eigen(k: &Matrix, m: &Matrix) -> Result<Vec<(f64, Vec<f64>)>, Failure> {
    let n = k.len();
    let mut l = vec![vec![0.; n]; n];
    for i in 0..n {
        for j in 0..=i {
            let sum: f64 = (0..j).map(|p| l[i][p] * l[j][p]).sum();
            if i == j {
                let left = m[i][i] - sum;
                if left <= 1e-12 * m[i][i].abs() {
                    return Err(Failure::Inexact);
                }
                l[i][i] = left.sqrt();
            } else {
                l[i][j] = (m[i][j] - sum) / l[j][j];
            }
        }
    }
    // A = L^-1 K L^-T
    let forward = |b: &[f64]| -> Vec<f64> {
        let mut x = b.to_vec();
        for i in 0..n {
            let sum: f64 = (0..i).map(|p| l[i][p] * x[p]).sum();
            x[i] = (x[i] - sum) / l[i][i];
        }
        x
    };
    let half: Matrix = k.iter().map(|row| forward(row)).collect();
    let across: Matrix = (0..n)
        .map(|j| half.iter().map(|r| r[j]).collect())
        .collect();
    let mut a: Matrix = across.iter().map(|row| forward(row)).collect();
    let mut v: Matrix = (0..n)
        .map(|i| (0..n).map(|j| f64::from(u8::from(i == j))).collect())
        .collect();
    let size = a.iter().flatten().fold(0f64, |s, x| s.max(x.abs()));
    for _ in 0..60 {
        let mut left = 0f64;
        for p in 0..n {
            for q in p + 1..n {
                left = left.max(a[p][q].abs());
                if a[p][q].abs() <= 1e-14 * size {
                    continue;
                }
                let theta = (a[q][q] - a[p][p]) / (2. * a[p][q]);
                let t = theta.signum() / (theta.abs() + theta.hypot(1.));
                let c = t.hypot(1.).recip();
                let s = t * c;
                for row in &mut a {
                    let (x, y) = (row[p], row[q]);
                    (row[p], row[q]) = (c * x - s * y, s * x + c * y);
                }
                for r in 0..n {
                    let (x, y) = (a[p][r], a[q][r]);
                    (a[p][r], a[q][r]) = (c * x - s * y, s * x + c * y);
                }
                for row in &mut v {
                    let (x, y) = (row[p], row[q]);
                    (row[p], row[q]) = (c * x - s * y, s * x + c * y);
                }
            }
        }
        if left <= 1e-14 * size {
            break;
        }
    }
    // Back from y to x = L^-T y
    Ok((0..n)
        .map(|j| {
            let mut x: Vec<f64> = v.iter().map(|r| r[j]).collect();
            for i in (0..n).rev() {
                let sum: f64 = (i + 1..n).map(|p| l[p][i] * x[p]).sum();
                x[i] = (x[i] - sum) / l[i][i];
            }
            (a[j][j], x)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::super::statics::tests::{G, balancer, block, cart, legs};
    use super::*;

    #[test]
    fn a_standing_block_and_a_cart_do_not_fall() {
        for m in [
            block(0.3, 0.2, 0.2),
            cart(0.06, 1., 0.1),
            legs(None, 0., false),
        ] {
            assert_eq!(falls(&m, G).unwrap(), []);
        }
    }

    #[test]
    fn a_balancer_falls_like_a_cart_with_a_pole() {
        // Body M = 8 kg, l = 0.4 m above the axle, own inertia J about the axle's direction; two wheels of
        // mass w, radius 0.1 m and spin inertia I each. With x the axle's way and a the lean:
        //   (M + 2w + 2I/r^2) x" + M l a" = 0        and        M l x" + (M l^2 + J) a" = M g l a.
        // So a" = M g l a / (M l^2 + J - (M l)^2 / (M + 2w + 2I/r^2)).
        let mut m = balancer();
        m.links[0].inertia = [0.2, 0.3, 0.2, 0., 0., 0.];
        for l in &mut m.links[1..] {
            l.mass_kg = 0.5;
            l.inertia = [0.001, 0.0025, 0.001, 0., 0., 0.];
        }
        let rolling: f64 = 8. + 2. * 0.5 + 2. * 0.0025 / 0.01;
        let ml: f64 = 8. * 0.4;
        let square = ml * G / (ml * 0.4 + 0.3 - ml * ml / rolling);
        let found = falls(&m, G).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            (found[0].time_constant_s * square.sqrt() - 1.).abs() < 1e-5,
            "{found:?} {square}"
        );
        assert_eq!(found[0].drives, [1, 2]);
        // Without drives nothing can catch it.
        for l in &mut m.links {
            l.effort = Effort::Passive;
        }
        assert!(falls(&m, G).unwrap()[0].drives.is_empty());
    }

    #[test]
    fn axes_that_are_a_little_off_do_not_stop_a_balancer_from_rolling() {
        // Both rims of each wheel touch, and the axes are off by what is left of a quarter turn written as 1.5708, or by
        // a degree of toe-in.
        let mut m = balancer();
        m.links[0].inertia = [0.2, 0.3, 0.2, 0., 0., 0.];
        for l in &mut m.links[1..] {
            l.mass_kg = 0.5;
            l.inertia = [0.001, 0.0025, 0.001, 0., 0., 0.];
        }
        let exact = falls(&m, G).unwrap()[0].time_constant_s;
        for off in [3.7e-6f64, 1f64.to_radians()] {
            let mut m = m.clone();
            for (l, sign) in m.links[1..].iter_mut().zip([1., -1.]) {
                if let Motion::Turn { axis, .. } = &mut l.motion {
                    *axis = [sign * off.sin(), off.cos(), 0.];
                }
            }
            let rims = |s: &Support| {
                [-0.015, 0.015].map(|y| Support {
                    at: [s.at[0], s.at[1] + y, s.at[2]],
                    ..*s
                })
            };
            m.supports = m.supports.iter().flat_map(rims).collect();
            let found = falls(&m, G).unwrap();
            assert_eq!(found.len(), 1, "{off}: {found:?}");
            assert_eq!(found[0].drives, [1, 2]);
            let ratio = found[0].time_constant_s / exact;
            assert!((ratio - 1.).abs() < 1e-2, "{off}: {ratio}");
        }
    }

    #[test]
    fn a_robot_on_two_feet_in_a_row_tips_about_their_line() {
        // A block of mass m on two point feet: pendulum about the line, a" = g h a / (h^2 + J/m).
        let mut m = block(0.3, 0.2, 0.2);
        m.supports.truncate(2);
        for s in &mut m.supports {
            s.at[1] = 0.;
        }
        m.supports[1].at[0] = -m.supports[0].at[0];
        m.links[0].inertia = [0.03, 0.04, 0.05, 0., 0., 0.];
        let square = G * 0.2 / (0.04 + 0.03 / 3.);
        let found = falls(&m, G).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            (found[0].time_constant_s * f64::sqrt(square) - 1.).abs() < 1e-5,
            "{found:?}"
        );
    }
}
