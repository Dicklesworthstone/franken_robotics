//! A small dense linear program: minimise `c·x` subject to `A x = b`, `x >= 0`.
//! Two-phase simplex method. Each corner is computed from the numbers as given, with a fresh factorisation of
//! the basis, so rounding errors do not add up from step to step. The callers scale their rows to about one,
//! which is what the fixed tolerances rely on.
//! Every answer is checked against the equations: a solution must solve them, and an "infeasible" must come
//! with prices that prove it (Farkas). A result that fails this is an error.

/// Smaller entries count as zero.
const TINY: f64 = 1e-9;
/// Largest error of a checked answer.
const CHECKED: f64 = 1e-7;
/// Far more steps than a robot with 128 links needs. Reaching it is an error, never an answer.
const MAX_STEPS: usize = 20_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Solution {
    Optimal {
        x: Vec<f64>,
        value: f64,
    },
    /// No `x` satisfies the equations; `gap` is the smallest possible sum of their errors.
    Infeasible {
        gap: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Shape,
    NotFinite,
    Unbounded,
    TooManySteps,
    /// Rounding spoiled the answer.
    Inexact,
}

fn times(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// A square matrix in triangular factors, its rows in the order of the largest pivots.
struct Factors {
    lu: Vec<Vec<f64>>,
    order: Vec<usize>,
}

impl Factors {
    /// From columns. `None` if they are not independent.
    fn new(columns: &[&[f64]]) -> Option<Self> {
        let m = columns.len();
        let mut lu: Vec<Vec<f64>> = (0..m)
            .map(|i| columns.iter().map(|c| c[i]).collect())
            .collect();
        let mut order: Vec<usize> = (0..m).collect();
        for k in 0..m {
            let best = (k..m).max_by(|&a, &b| lu[a][k].abs().total_cmp(&lu[b][k].abs()))?;
            if lu[best][k].abs() < 1e-13 {
                return None;
            }
            lu.swap(k, best);
            order.swap(k, best);
            let (above, below) = lu.split_at_mut(k + 1);
            let pivot = &above[k];
            for row in below {
                let by = row[k] / pivot[k];
                row[k] = by;
                if by != 0. {
                    for (r, p) in row[k + 1..].iter_mut().zip(&pivot[k + 1..]) {
                        *r -= by * p;
                    }
                }
            }
        }
        Some(Self { lu, order })
    }

    /// `B x = b`
    fn solve(&self, b: &[f64]) -> Vec<f64> {
        let mut x: Vec<f64> = self.order.iter().map(|&i| b[i]).collect();
        for i in 0..x.len() {
            x[i] -= times(&self.lu[i][..i], &x[..i]);
        }
        for i in (0..x.len()).rev() {
            x[i] = (x[i] - times(&self.lu[i][i + 1..], &x[i + 1..])) / self.lu[i][i];
        }
        x
    }

    /// `y B = c`
    fn solve_left(&self, c: &[f64]) -> Vec<f64> {
        let m = c.len();
        let mut z = c.to_vec();
        for i in 0..m {
            let sum: f64 = (0..i).map(|j| self.lu[j][i] * z[j]).sum();
            z[i] = (z[i] - sum) / self.lu[i][i];
        }
        for i in (0..m).rev() {
            let sum: f64 = (i + 1..m).map(|j| self.lu[j][i] * z[j]).sum();
            z[i] -= sum;
        }
        let mut y = vec![0.; m];
        for (&i, v) in self.order.iter().zip(z) {
            y[i] = v;
        }
        y
    }
}

/// Where one phase ends: the values of the basic columns and the price of each equation.
struct Corner {
    values: Vec<f64>,
    prices: Vec<f64>,
}

struct Program<'a> {
    /// The `real` columns, then one helper per equation. Helpers only serve to start.
    columns: Vec<Vec<f64>>,
    real: usize,
    rhs: &'a [f64],
}

impl Program<'_> {
    /// Goes from corner to corner until no real column lowers the cost. With `helpers_stay_zero` a helper that
    /// is still basic leaves as soon as a step would move it.
    fn descend(
        &self,
        cost: &[f64],
        basis: &mut [usize],
        helpers_stay_zero: bool,
    ) -> Result<Corner, Failure> {
        let mut idle = 0;
        for _ in 0..MAX_STEPS {
            let chosen: Vec<&[f64]> = basis.iter().map(|&j| self.columns[j].as_slice()).collect();
            let factors = Factors::new(&chosen).ok_or(Failure::Inexact)?;
            let values = factors.solve(self.rhs);
            let basic_cost: Vec<f64> = basis.iter().map(|&j| cost[j]).collect();
            let prices = factors.solve_left(&basic_cost);
            // The largest gain first. After many steps without progress always the smallest index, which cannot
            // go in circles (Bland).
            let careful = idle > 4 * basis.len();
            let mut enter: Option<(usize, f64)> = None;
            for j in (0..self.real).filter(|j| !basis.contains(j)) {
                let gain = cost[j] - times(&prices, &self.columns[j]);
                if gain < -TINY && enter.is_none_or(|(_, best)| !careful && gain < best) {
                    enter = Some((j, gain));
                }
            }
            let Some((enter, _)) = enter else {
                return Ok(Corner { values, prices });
            };
            let step = factors.solve(&self.columns[enter]);
            let mut leave: Option<(usize, f64)> = None;
            for (i, &d) in step.iter().enumerate() {
                let held = helpers_stay_zero && basis[i] >= self.real;
                if d <= TINY && !(held && d < -TINY) {
                    continue;
                }
                let ratio = if held { 0. } else { values[i].max(0.) / d };
                let better = leave.is_none_or(|(k, best)| {
                    if (ratio - best).abs() > TINY {
                        ratio < best
                    } else if careful {
                        basis[i] < basis[k]
                    } else {
                        d.abs() > step[k].abs()
                    }
                });
                if better {
                    leave = Some((i, ratio));
                }
            }
            let (row, ratio) = leave.ok_or(Failure::Unbounded)?;
            idle = if ratio > TINY { 0 } else { idle + 1 };
            basis[row] = enter;
        }
        Err(Failure::TooManySteps)
    }
}

pub fn minimise(cost: &[f64], rows: &[Vec<f64>], rhs: &[f64]) -> Result<Solution, Failure> {
    let n = cost.len();
    let m = rows.len();
    if rhs.len() != m || rows.iter().any(|r| r.len() != n) {
        return Err(Failure::Shape);
    }
    let all = cost.iter().chain(rhs).chain(rows.iter().flatten());
    if !all.into_iter().all(|v| v.is_finite()) {
        return Err(Failure::NotFinite);
    }
    let mut columns: Vec<Vec<f64>> = (0..n)
        .map(|j| rows.iter().map(|r| r[j]).collect())
        .collect();
    columns.extend((0..m).map(|i| {
        let mut unit = vec![0.; m];
        unit[i] = if rhs[i] < 0. { -1. } else { 1. };
        unit
    }));
    let program = Program {
        columns,
        real: n,
        rhs,
    };
    let mut basis: Vec<usize> = (n..n + m).collect();
    let mut helpers = vec![0.; n];
    helpers.resize(n + m, 1.);
    let start = program.descend(&helpers, &mut basis, false)?;
    let gap: f64 = basis
        .iter()
        .zip(&start.values)
        .filter(|&(&j, _)| j >= n)
        .map(|(_, v)| v.max(0.))
        .sum();
    if gap > CHECKED {
        // Prices y with y·A <= 0 and y·b > 0: no x >= 0 can satisfy A x = b.
        let y = &start.prices;
        let size = y.iter().fold(1f64, |a, v| a.max(v.abs()));
        let proved = times(y, rhs) > 0.5 * CHECKED * size
            && program.columns[..n]
                .iter()
                .all(|c| times(y, c) <= 0.1 * CHECKED * size);
        return if proved {
            Ok(Solution::Infeasible { gap })
        } else {
            Err(Failure::Inexact)
        };
    }
    let mut full = cost.to_vec();
    full.resize(n + m, 0.);
    let end = program.descend(&full, &mut basis, true)?;
    let mut x = vec![0.; n];
    for (&j, v) in basis.iter().zip(&end.values) {
        if j < n {
            x[j] = v.max(0.);
        }
    }
    let solves = rows.iter().zip(rhs).all(|(row, b)| {
        let terms = row.iter().zip(&x).map(|(a, v)| a * v);
        let size = terms.clone().fold(b.abs().max(1.), |s, v| s.max(v.abs()));
        (terms.sum::<f64>() - b).abs() <= CHECKED * size
    });
    if !solves {
        return Err(Failure::Inexact);
    }
    let value = times(cost, &x);
    Ok(Solution::Optimal { x, value })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn best(cost: &[f64], rows: &[&[f64]], rhs: &[f64]) -> (Vec<f64>, f64) {
        let rows: Vec<_> = rows.iter().map(|r| r.to_vec()).collect();
        match minimise(cost, &rows, rhs) {
            Ok(Solution::Optimal { x, value }) => (x, value),
            other => panic!("expected an optimum, got {other:?}"),
        }
    }

    #[test]
    fn a_textbook_program_has_its_known_corner() {
        // maximise 3a + 5b with a <= 4, 2b <= 12, 3a + 2b <= 18: corner (2, 6), value 36.
        let (x, value) = best(
            &[-3., -5., 0., 0., 0.],
            &[
                &[1., 0., 1., 0., 0.],
                &[0., 2., 0., 1., 0.],
                &[3., 2., 0., 0., 1.],
            ],
            &[4., 12., 18.],
        );
        assert!((x[0] - 2.).abs() < 1e-12 && (x[1] - 6.).abs() < 1e-12);
        assert!((value + 36.).abs() < 1e-12);
    }

    #[test]
    fn beale_s_cycling_example_ends_at_its_optimum() {
        // Dantzig's rule cycles for ever on this one. Optimum -1/20 at x = (1/25, 0, 1, 0).
        let (x, value) = best(
            &[-0.75, 150., -0.02, 6., 0., 0., 0.],
            &[
                &[0.25, -60., -0.04, 9., 1., 0., 0.],
                &[0.5, -90., -0.02, 3., 0., 1., 0.],
                &[0., 0., 1., 0., 0., 0., 1.],
            ],
            &[0., 0., 1.],
        );
        assert!((value + 0.05).abs() < 1e-12, "{value}");
        assert!((x[0] - 0.04).abs() < 1e-12 && (x[2] - 1.).abs() < 1e-12);
    }

    #[test]
    fn contradictions_and_repeated_rows_are_told_apart() {
        let gap = minimise(&[1.], &[vec![1.], vec![1.]], &[1., 2.]);
        assert!(
            matches!(gap, Ok(Solution::Infeasible { gap }) if (gap - 1.).abs() < 1e-12),
            "{gap:?}"
        );
        // The sum of two unknowns that cannot be negative is not -1.
        let sign = minimise(&[0., 0.], &[vec![1., 1.]], &[-1.]);
        assert!(matches!(sign, Ok(Solution::Infeasible { .. })), "{sign:?}");
        let (x, _) = best(&[1., 0.], &[&[1., 1.], &[2., 2.]], &[1., 2.]);
        assert_eq!(x, [0., 1.]);
    }

    #[test]
    fn an_answer_that_rounding_has_spoiled_is_refused() {
        // Two unknowns with sum 1 and a difference that only an entry of 1e-9 sees. Pivoting on that entry
        // turns an error of 1e-16 into one of 1e-7 and more. The answer is right or refused, never wrong.
        for tiny in [1.1e-9, 3e-9, 1e-8] {
            let rows = vec![vec![1., 1., 1.], vec![tiny, -tiny, 0.3], vec![0.7, 0.1, 0.]];
            let rhs = [1., 0., 0.4];
            match minimise(&[0., 0., 1.], &rows, &rhs) {
                Ok(Solution::Optimal { x, .. }) => {
                    for (r, b) in rows.iter().zip(rhs) {
                        let sum: f64 = r.iter().zip(&x).map(|(a, v)| a * v).sum();
                        assert!((sum - b).abs() < 1e-6, "{tiny} {x:?}");
                    }
                }
                Err(Failure::Inexact) => {}
                other => panic!("{tiny}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_program_without_an_answer_is_a_failure() {
        assert_eq!(
            minimise(&[-1., 0.], &[vec![1., -1.]], &[0.]),
            Err(Failure::Unbounded)
        );
        assert_eq!(minimise(&[1.], &[vec![1., 2.]], &[0.]), Err(Failure::Shape));
        assert_eq!(
            minimise(&[f64::NAN], &[vec![1.]], &[0.]),
            Err(Failure::NotFinite)
        );
    }
}
