//! Optimal feedback for a small discrete linear system (RC2-14).
//!
//! The stabilising solution of `X = A'XA - A'XB (R + B'XB)^-1 B'XA + Q` comes from structured doubling: step `k` holds the
//! exact cost of `2^k` periods, so a dozen steps settle a system whose slowest mode needs thousands. The answer is
//! checked against the equation itself and by the decay of the closed loop.
use frob_algebra::dense::{AlgebraError, DenseMatrix, PreparedDense};

/// Doublings before giving up. `2^40` control periods are more than a year at 1 kHz.
const DOUBLINGS: usize = 40;
/// Largest residual of the equation, relative to its solution.
const RESIDUAL: f64 = 1e-8;
/// Squarings in the check that the closed loop dies out.
const SQUARINGS: usize = 24;

/// `u = -gain x` minimises the sum of `x'Qx + u'Ru` along `x+ = A x + B u`.
#[derive(Debug, Clone, PartialEq)]
pub struct Regulator {
    pub gain: DenseMatrix,
    /// The cost still to come from a state `x` is `x' cost x`.
    pub cost: DenseMatrix,
    /// Residual of the equation, relative to `cost`.
    pub residual: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RiccatiError {
    Algebra(AlgebraError),
    /// No feedback was found. `residual` says how far the iteration was from the equation.
    NoSolution {
        residual: f64,
    },
    /// The equation is solved, but the loop it closes does not die out.
    NotStable,
}

impl From<AlgebraError> for RiccatiError {
    fn from(e: AlgebraError) -> Self {
        Self::Algebra(e)
    }
}

impl std::fmt::Display for RiccatiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Algebra(e) => e.fmt(f),
            Self::NoSolution { residual } => {
                write!(f, "no stabilising feedback, relative residual {residual:e}")
            }
            Self::NotStable => f.write_str("the closed loop does not die out"),
        }
    }
}

impl std::error::Error for RiccatiError {}

type Result<T> = std::result::Result<T, RiccatiError>;

/// `left^-1 right`, column by column.
fn solve(left: &DenseMatrix, right: &DenseMatrix) -> Result<DenseMatrix> {
    let prepared = PreparedDense::new(left)?;
    let mut out = DenseMatrix::zeros(right.rows(), right.cols());
    for c in 0..right.cols() {
        let column: Vec<f64> = (0..right.rows()).map(|r| right.get(r, c)).collect();
        for (r, x) in prepared.solve(&column)?.into_iter().enumerate() {
            out.set(r, c, x);
        }
    }
    Ok(out)
}

/// Rounding leaves a symmetric product slightly lopsided, and doubling would square the difference.
fn symmetric(m: &DenseMatrix) -> DenseMatrix {
    let mut out = m.clone();
    for r in 0..m.rows() {
        for c in 0..r {
            let mean = (m.get(r, c) + m.get(c, r)) / 2.;
            out.set(r, c, mean);
            out.set(c, r, mean);
        }
    }
    out
}

fn gain(a: &DenseMatrix, b: &DenseMatrix, r: &DenseMatrix, x: &DenseMatrix) -> Result<DenseMatrix> {
    let bx = b.transpose().matmul(x)?;
    solve(&r.add(&bx.matmul(b)?)?, &bx.matmul(a)?)
}

/// `X - (A'XA - A'XB gain + Q)`, relative to `X`.
fn residual(
    a: &DenseMatrix,
    b: &DenseMatrix,
    q: &DenseMatrix,
    x: &DenseMatrix,
    k: &DenseMatrix,
) -> Result<f64> {
    let ax = a.transpose().matmul(x)?;
    let right = ax.matmul(a)?.sub(&ax.matmul(b)?.matmul(k)?)?.add(q)?;
    Ok(x.sub(&right)?.frobenius_norm() / x.frobenius_norm().max(f64::MIN_POSITIVE))
}

pub fn regulator(
    a: &DenseMatrix,
    b: &DenseMatrix,
    q: &DenseMatrix,
    r: &DenseMatrix,
) -> Result<Regulator> {
    let n = a.rows();
    let identity = DenseMatrix::identity(n);
    let (mut step, mut g, mut h) = (
        a.clone(),
        symmetric(&b.matmul(&solve(r, &b.transpose())?)?),
        symmetric(q),
    );
    let mut best: Option<Regulator> = None;
    for _ in 0..DOUBLINGS {
        let w = identity.add(&g.matmul(&h)?)?;
        let (Ok(wa), Ok(wg)) = (solve(&w, &step), solve(&w, &g)) else {
            break;
        };
        let across = step.transpose();
        g = symmetric(&g.add(&step.matmul(&wg)?.matmul(&across)?)?);
        let next = symmetric(&h.add(&across.matmul(&h)?.matmul(&wa)?)?);
        step = step.matmul(&wa)?;
        if !next.frobenius_norm().is_finite() || !step.frobenius_norm().is_finite() {
            break;
        }
        let moved = next.sub(&h)?.frobenius_norm() / next.frobenius_norm().max(f64::MIN_POSITIVE);
        h = next;
        if moved < 1e-9 {
            let gain = gain(a, b, r, &h)?;
            let residual = residual(a, b, q, &h, &gain)?;
            if best.as_ref().is_none_or(|b| residual < b.residual) {
                best = Some(Regulator {
                    gain,
                    cost: h.clone(),
                    residual,
                });
            } else {
                break; // rounding has the last word from here on
            }
        }
    }
    let found = best.ok_or(RiccatiError::NoSolution {
        residual: f64::INFINITY,
    })?;
    if found.residual > RESIDUAL {
        return Err(RiccatiError::NoSolution {
            residual: found.residual,
        });
    }
    if dies_out(&a.sub(&b.matmul(&found.gain)?)?)? {
        Ok(found)
    } else {
        Err(RiccatiError::NotStable)
    }
}

/// Whether the powers of a matrix go to zero.
pub fn dies_out(m: &DenseMatrix) -> Result<bool> {
    let mut power = m.clone();
    for _ in 0..SQUARINGS {
        let size = power.frobenius_norm();
        if size < 0.5 {
            return Ok(true);
        }
        if size.is_nan() || size >= 1e100 {
            return Ok(false);
        }
        power = power.matmul(&power)?;
    }
    Ok(false)
}

/// How well the inputs reach each direction of the first `states` numbers of the state within `periods`.
///
/// Returns the least reachable direction (a unit vector) and its share of the most reachable one, both measured by the
/// energy that unit inputs bring: 0 means that no input moves the state that way. The numbers behind `states` are inputs
/// that wait their turn. A wheel that follows its input at once always moves as the last of them says, so no input ever
/// moves the two apart, and nothing needs to.
pub fn least_reachable(
    a: &DenseMatrix,
    b: &DenseMatrix,
    periods: usize,
    states: usize,
) -> Result<(Vec<f64>, f64)> {
    let mut reach = DenseMatrix::zeros(a.rows(), a.rows());
    let mut column = b.clone();
    for _ in 0..periods {
        reach = reach.add(&column.matmul(&column.transpose())?)?;
        column = a.matmul(&column)?;
    }
    let n = states;
    let mut own = DenseMatrix::zeros(n, n);
    for r in 0..n {
        for c in 0..n {
            own.set(r, c, reach.get(r, c));
        }
    }
    let (values, vectors) = principal_axes(&symmetric(&own));
    let (low, high) = (0..n).fold((0, 0), |(l, h), i| {
        (
            if values[i] < values[l] { i } else { l },
            if values[i] > values[h] { i } else { h },
        )
    });
    let share = if values[high] > 0. {
        (values[low] / values[high]).max(0.)
    } else {
        0.
    };
    Ok(((0..n).map(|r| vectors.get(r, low)).collect(), share))
}

/// Eigenvalues and eigenvectors (columns) of a symmetric matrix by Jacobi rotations.
fn principal_axes(m: &DenseMatrix) -> (Vec<f64>, DenseMatrix) {
    let n = m.rows();
    let (mut d, mut v) = (m.clone(), DenseMatrix::identity(n));
    for _ in 0..60 {
        let mut turned = false;
        for p in 0..n {
            for q in p + 1..n {
                let off = d.get(p, q);
                if off.abs() <= f64::EPSILON * (d.get(p, p) * d.get(q, q)).abs().sqrt() {
                    continue;
                }
                turned = true;
                let tau = (d.get(q, q) - d.get(p, p)) / (2. * off);
                let t = if tau >= 0. { 1. } else { -1. } / (tau.abs() + tau.hypot(1.));
                let c = 1. / t.hypot(1.);
                let s = t * c;
                for i in 0..n {
                    let (x, y) = (d.get(i, p), d.get(i, q));
                    d.set(i, p, c * x - s * y);
                    d.set(i, q, s * x + c * y);
                }
                for i in 0..n {
                    let (x, y) = (d.get(p, i), d.get(q, i));
                    d.set(p, i, c * x - s * y);
                    d.set(q, i, s * x + c * y);
                    let (x, y) = (v.get(i, p), v.get(i, q));
                    v.set(i, p, c * x - s * y);
                    v.set(i, q, s * x + c * y);
                }
            }
        }
        if !turned {
            break;
        }
    }
    ((0..n).map(|i| d.get(i, i)).collect(), v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matrix(rows: usize, data: &[f64]) -> DenseMatrix {
        DenseMatrix::from_row_major(rows, data.len() / rows, data.to_vec()).unwrap()
    }

    /// One state: `x = a^2 x - a^2 b^2 x^2 / (r + b^2 x) + q` is a quadratic with one positive root.
    #[test]
    fn one_state_has_the_closed_form() {
        for (a, b, q, r) in [
            (1.2_f64, 0.5_f64, 1.0_f64, 2.0_f64),
            (0.9, 1., 1e-3, 1.),
            (1., 0.02, 4., 0.1),
        ] {
            let half = r - a * a * r - q * b * b;
            let x = (-half + (half * half + 4. * b * b * q * r).sqrt()) / (2. * b * b);
            let found = regulator(
                &matrix(1, &[a]),
                &matrix(1, &[b]),
                &matrix(1, &[q]),
                &matrix(1, &[r]),
            )
            .unwrap();
            assert!(
                (found.cost.get(0, 0) / x - 1.).abs() < 1e-10,
                "{} against {x}",
                found.cost.get(0, 0)
            );
            let k = a * b * x / (r + b * b * x);
            assert!((found.gain.get(0, 0) / k - 1.).abs() < 1e-10);
            assert!((a - b * k).abs() < 1.);
        }
    }

    /// An inverted pendulum on a trolley, sampled at 20 ms: the cost really is the sum it claims to be.
    #[test]
    fn the_cost_is_what_the_closed_loop_pays() {
        let h = 0.02;
        let a = matrix(
            4,
            &[
                1., 0., h, 0., 0., 1.004, 0., h, 0., -0.02, 1., 0., 0., 0.4, 0., 1.004,
            ],
        );
        let b = matrix(4, &[0.0002, -0.0004, 0.02, -0.04]);
        let q = matrix(
            4,
            &[
                1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 0.1, 0., 0., 0., 0., 0.1,
            ],
        );
        let r = matrix(1, &[0.5]);
        let found = regulator(&a, &b, &q, &r).unwrap();
        assert!(found.residual < RESIDUAL);
        let start = [0.1, -0.05, 0.2, 0.3];
        let (mut x, mut paid) = (start.to_vec(), 0.);
        for _ in 0..20_000 {
            let u = -found.gain.matvec(&x).unwrap()[0];
            paid += q
                .matvec(&x)
                .unwrap()
                .iter()
                .zip(&x)
                .map(|(a, b)| a * b)
                .sum::<f64>()
                + 0.5 * u * u;
            x = a
                .matvec(&x)
                .unwrap()
                .iter()
                .enumerate()
                .map(|(i, v)| v + b.get(i, 0) * u)
                .collect();
        }
        let promised: f64 = found
            .cost
            .matvec(&start)
            .unwrap()
            .iter()
            .zip(start)
            .map(|(a, b)| a * b)
            .sum();
        assert!(
            (paid / promised - 1.).abs() < 1e-9,
            "{paid} against {promised}"
        );
        assert!(x.iter().all(|v| v.abs() < 1e-9));
    }

    #[test]
    fn a_growing_mode_out_of_reach_is_refused() {
        let a = matrix(2, &[1.1, 0., 0., 0.9]);
        let (q, r) = (DenseMatrix::identity(2), DenseMatrix::identity(1));
        assert!(regulator(&a, &matrix(2, &[0., 1.]), &q, &r).is_err());
        assert!(regulator(&a, &matrix(2, &[1., 0.]), &q, &r).is_ok());
    }

    #[test]
    fn the_least_reachable_direction_is_named() {
        // Two trolleys pushed by one input with the same strength: their difference never moves.
        let a = DenseMatrix::identity(2);
        let (way, share) = least_reachable(&a, &matrix(2, &[1., 1.]), 10, 2).unwrap();
        assert!(share < 1e-15, "{share}");
        assert!((way[0] + way[1]).abs() < 1e-9 && (way[0].abs() - 0.5_f64.sqrt()).abs() < 1e-9);
        let a = matrix(2, &[1., 0.1, 0., 1.]);
        let (_, share) = least_reachable(&a, &matrix(2, &[0., 1.]), 10, 2).unwrap();
        assert!(share > 1e-3, "{share}");
    }

    #[test]
    fn an_input_that_waits_is_no_state_of_the_robot() {
        // Place, speed and the last input. The speed is always the last input, so their difference never moves.
        let a = matrix(3, &[1., 0.1, 0., 0., 0., 0., 0., 0., 0.]);
        let b = matrix(3, &[0., 1., 1.]);
        assert!(least_reachable(&a, &b, 10, 3).unwrap().1 < 1e-15);
        // The place gets 0.1 from each of nine unit inputs, the speed 1 from the last one: 0.09 to 1.
        let (way, share) = least_reachable(&a, &b, 10, 2).unwrap();
        assert!((share - 0.09).abs() < 1e-12, "{share}");
        assert!(
            way.len() == 2 && (way[0].abs() - 1.).abs() < 1e-9,
            "{way:?}"
        );
    }

    #[test]
    fn axes_of_a_known_matrix() {
        let (values, v) = principal_axes(&matrix(3, &[2., 1., 0., 1., 2., 0., 0., 0., 5.]));
        let mut sorted = values.clone();
        sorted.sort_by(f64::total_cmp);
        for (x, y) in sorted.iter().zip([1., 3., 5.]) {
            assert!((x - y).abs() < 1e-12);
        }
        let back = v
            .transpose()
            .matmul(&v)
            .unwrap()
            .sub(&DenseMatrix::identity(3))
            .unwrap();
        assert!(back.frobenius_norm() < 1e-14);
    }
}
