//! Rank certificate for the measured, fixed-support variational system.
//! Streaming Givens QR followed by one-sided Jacobi on R avoids squaring
//! the condition number. Forming OᵀO loses null directions near 1e-10.

use super::{
    Covariance, EstimateError, Linearization, MAX_OBS, MAX_STATE, eye, product, transpose,
};

#[derive(Clone, Debug)]
pub struct Observability {
    n: usize,
    count: usize,
    transition: Covariance,
    upper: Covariance,
    gauge_max: [f64; 4],
}

#[derive(Clone, Debug)]
pub struct GaugeReport {
    pub singular_values: Vec<f64>,
    pub rows: usize,
    pub nullity: usize,
    /// Maximum absolute response to yaw and each common translation.
    pub gauge_max: [f64; 4],
}

impl GaugeReport {
    /// Measured gap on *both* sides of the prescribed rank threshold.
    pub fn resolves(&self, expected: usize) -> bool {
        self.nullity == expected
            && expected < self.singular_values.len()
            && self.singular_values[expected]
                > 1e-6 * self.singular_values[self.singular_values.len() - 1]
    }
}

impl Default for Observability {
    fn default() -> Self {
        Self {
            n: 0,
            count: 0,
            transition: eye(MAX_STATE),
            upper: [[0.; MAX_STATE]; MAX_STATE],
            gauge_max: [0.; 4],
        }
    }
}

impl Observability {
    pub fn push(&mut self, step: &Linearization) -> Result<(), EstimateError> {
        let n = step.dimension;
        if !(18..=MAX_STATE).contains(&n)
            || !n.is_multiple_of(3)
            || step.rows == 0
            || step.rows > MAX_OBS
            || (self.n != 0 && self.n != n)
        {
            return Err(EstimateError::InvalidInput);
        }
        // The first measured state is the reference epoch. Its H is
        // unmodified. Each later H sees the product from that epoch.
        if self.n != 0 {
            self.transition = product(&step.transition, &self.transition, n, n, n);
        }
        self.n = n;
        let rows = product(&step.observation, &self.transition, step.rows, n, n);
        for mut row in rows.into_iter().take(step.rows) {
            if !row[..n].iter().all(|x| x.is_finite()) {
                return Err(EstimateError::Arithmetic);
            }
            self.count += 1;
            self.gauge_max[0] = self.gauge_max[0].max(row[2].abs());
            for j in 0..3 {
                let displacement = (6 + j..n - 6).step_by(3).map(|i| row[i]).sum::<f64>();
                self.gauge_max[j + 1] = self.gauge_max[j + 1].max(displacement.abs());
            }
            for i in 0..n {
                let b = row[i];
                if b == 0. {
                    continue;
                }
                let a = self.upper[i][i];
                let hyp = a.hypot(b);
                let (c, s) = (a / hyp, b / hyp);
                self.upper[i][i] = hyp;
                for (x, y) in self.upper[i][i + 1..n].iter_mut().zip(&mut row[i + 1..n]) {
                    (*x, *y) = (c * *x + s * *y, -s * *x + c * *y);
                }
            }
        }
        Ok(())
    }

    pub fn report(&self) -> Result<GaugeReport, EstimateError> {
        let n = self.n;
        if n == 0 || self.count < n {
            return Err(EstimateError::Window);
        }
        let mut columns = transpose(self.upper);
        let scale = self.upper.iter().flatten().map(|x| x * x).sum::<f64>();
        if !scale.is_finite() || scale == 0. {
            return Err(EstimateError::Arithmetic);
        }
        let dot = |a: &[f64; MAX_STATE], b: &[f64; MAX_STATE]| {
            a[..n].iter().zip(b).map(|(x, y)| x * y).sum::<f64>()
        };
        for _ in 0..80 {
            let mut changed = false;
            for j in 1..n {
                let (before, after) = columns.split_at_mut(j);
                let b = &mut after[0];
                for a in before {
                    let aa = dot(a, a);
                    let bb = dot(b, b);
                    if aa.min(bb) < 1e-30 * scale {
                        continue;
                    }
                    let ab = dot(a, b);
                    if ab.abs() <= 8. * f64::EPSILON * (aa * bb).sqrt() {
                        continue;
                    }
                    let tau = (bb - aa) / (2. * ab);
                    let t = 1_f64.copysign(tau) / (tau.abs() + tau.hypot(1.));
                    let c = 1. / t.hypot(1.);
                    let s = t * c;
                    for (x, y) in a[..n].iter_mut().zip(&mut b[..n]) {
                        (*x, *y) = (c * *x - s * *y, s * *x + c * *y);
                    }
                    changed = true;
                }
            }
            if !changed {
                let mut singular_values: Vec<_> = columns[..n]
                    .iter()
                    .map(|column| dot(column, column).sqrt())
                    .collect();
                singular_values.sort_by(f64::total_cmp);
                let nullity = singular_values
                    .iter()
                    .filter(|&&s| s < 1e-10 * singular_values[n - 1])
                    .count();
                return Ok(GaugeReport {
                    singular_values,
                    rows: self.count,
                    nullity,
                    gauge_max: self.gauge_max,
                });
            }
        }
        Err(EstimateError::Arithmetic)
    }
}
