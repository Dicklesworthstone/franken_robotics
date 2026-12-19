//! Chi-square bounds for independent samples and SPD covariance solves.

use super::api::*;

/// Compare a sum of independent quadratic forms to chi-square quantiles
/// before dividing by the number of samples. This also handles a changing
/// number of planted feet (and hence changing degrees of freedom).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChiSquare {
    pub count: usize,
    pub dof: usize,
    pub mean: f64,
    pub lower: f64,
    pub upper: f64,
}

impl ChiSquare {
    pub fn new(sum: f64, count: usize, dof: usize, confidence: f64) -> Result<Self, EstimateError> {
        if !sum.is_finite()
            || sum < 0.
            || count == 0
            || dof < count
            || !(0.0..1.0).contains(&confidence)
            || confidence == 0.
        {
            return Err(EstimateError::InvalidInput);
        }
        let tail = (1. - confidence) * 0.5;
        Ok(Self {
            count,
            dof,
            mean: sum / count as f64,
            lower: chi_square_quantile(dof, tail)? / count as f64,
            upper: chi_square_quantile(dof, 1. - tail)? / count as f64,
        })
    }
    pub fn inside(self) -> bool {
        (self.lower..=self.upper).contains(&self.mean)
    }

    /// One checked instant per independent run. No temporal averaging.
    pub fn independent_nees(endpoints: &[f64], confidence: f64) -> Result<Self, EstimateError> {
        if endpoints.iter().any(|&x| !x.is_finite() || x < 0.) {
            return Err(EstimateError::InvalidInput);
        }
        let dof = endpoints
            .len()
            .checked_mul(5)
            .ok_or(EstimateError::InvalidInput)?;
        Self::new(endpoints.iter().sum(), endpoints.len(), dof, confidence)
    }
}

// Compute log(x^a exp(-x) / Gamma(a)) without subtracting two enormous
// log-gammas near x=a. Shift small shapes away from the Stirling pole.
fn log_density_scale(mut a: f64, x: f64) -> f64 {
    let mut correction = 0.;
    while a < 12. {
        correction += (a / x).ln();
        a += 1.;
    }
    let t = 1. / (a * a);
    let stirling = (1. / 12.
        + t * (-1. / 360.
            + t * (1. / 1260. + t * (-1. / 1680. + t * (1. / 1188. - t * 691. / 360360.)))))
        / a;
    let dx = x - a;
    let ratio_log = if x < a * 0.5 {
        (x / a).ln()
    } else {
        (dx / a).ln_1p()
    };
    a * ratio_log - dx + 0.5 * (a / std::f64::consts::TAU).ln() - stirling + correction
}

fn gamma_below(a: f64, x: f64, p: f64) -> Result<bool, EstimateError> {
    if x == 0. {
        return Ok(true);
    }
    let f = log_density_scale(a, x).exp();
    if x < a + 1. {
        // Lower incomplete gamma, entire convergent series.
        let mut term = 1. / a;
        let mut sum = term;
        for k in 1..=200_000 {
            term *= x / (a + k as f64);
            sum += term;
            if term <= 2. * f64::EPSILON * sum {
                return Ok(f * sum < p);
            }
        }
    } else {
        // Complementary tail by the modified Lentz recurrence.
        const TINY: f64 = 1e-290;
        let floor = |v: f64| if v.abs() < TINY { TINY.copysign(v) } else { v };
        let mut b = x + 1. - a;
        let mut c = 1. / TINY;
        let mut d = 1. / b;
        let mut h = d;
        for k in 1..=200_000 {
            let k = k as f64;
            let n = k * (a - k);
            b += 2.;
            d = 1. / floor(b + n * d);
            c = floor(b + n / c);
            let delta = c * d;
            h *= delta;
            if (delta - 1.).abs() <= 4. * f64::EPSILON {
                // Compare the survival function directly. Computing 1 - Q
                // first loses several digits at the supported upper tail.
                return Ok(f * h > 1. - p);
            }
        }
    }
    Err(EstimateError::Arithmetic)
}

/// Invert P(dof/2,x/2) by bracketed bisection. No normal-tail substitution.
pub fn chi_square_quantile(dof: usize, p: f64) -> Result<f64, EstimateError> {
    if dof == 0 || dof > 1_000_000_000 || !(1e-12..=1. - 1e-12).contains(&p) {
        return Err(EstimateError::InvalidInput);
    }
    let a = dof as f64 * 0.5;
    let mut lo = 0.;
    let mut hi = 2. * a;
    while gamma_below(a, hi, p)? {
        hi *= 2.;
    }
    for _ in 0..128 {
        let mid = (lo + hi) * 0.5;
        if mid == lo || mid == hi {
            break;
        }
        if gamma_below(a, mid, p)? {
            lo = mid
        } else {
            hi = mid
        }
    }
    Ok(lo + hi)
}

#[derive(Clone)]
pub(super) struct Cholesky<const N: usize> {
    lower: Square<N>,
    size: usize,
}

impl<const N: usize> Cholesky<N> {
    pub fn factor(a: &Square<N>, size: usize) -> Result<Self, EstimateError> {
        if size > N {
            return Err(EstimateError::InvalidInput);
        }
        let mut sigma = [0.; N];
        for i in 0..size {
            let variance = a[i][i];
            if !variance.is_finite() || variance <= 0. {
                return Err(EstimateError::NonPositiveCovariance);
            }
            sigma[i] = variance.sqrt();
        }
        let mut lower = [[0.; N]; N];
        for i in 0..size {
            for j in 0..=i {
                let mut x = a[i][j];
                // Compare correlations. The larger variance alone can
                // conceal an impossible cross term between unlike units.
                let tolerance = 1e-12 * sigma[i] * sigma[j];
                if !x.is_finite() || !a[j][i].is_finite() || (x - a[j][i]).abs() > tolerance {
                    return Err(EstimateError::NonPositiveCovariance);
                }
                for k in 0..j {
                    x -= lower[i][k] * lower[j][k];
                }
                if !x.is_finite() || (i == j && x <= 0.) {
                    return Err(EstimateError::NonPositiveCovariance);
                }
                lower[i][j] = if i == j { x.sqrt() } else { x / lower[j][j] };
            }
        }
        Ok(Self { lower, size })
    }

    pub fn solve(&self, mut y: [f64; N]) -> [f64; N] {
        for i in 0..self.size {
            for j in 0..i {
                y[i] -= self.lower[i][j] * y[j];
            }
            y[i] /= self.lower[i][i];
        }
        for i in (0..self.size).rev() {
            for j in i + 1..self.size {
                y[i] -= self.lower[j][i] * y[j];
            }
            y[i] /= self.lower[i][i];
        }
        y
    }
}

pub(super) fn quadratic<const N: usize>(
    cov: &Square<N>,
    residual: [f64; N],
    size: usize,
) -> Result<f64, EstimateError> {
    let solved = Cholesky::factor(cov, size)?.solve(residual);
    let value: f64 = residual[..size]
        .iter()
        .zip(solved)
        .map(|(x, y)| x * y)
        .sum();
    if value.is_finite() && value >= 0. {
        Ok(value)
    } else {
        Err(EstimateError::Arithmetic)
    }
}

impl InnovationRecord {
    /// Select the principal covariance of the accepted rows. Counting
    /// inflated slip residuals would spuriously lower the normalized sum.
    pub fn accepted_nis(&self) -> Result<Option<(f64, usize)>, EstimateError> {
        if self.dimension > MAX_OBS {
            return Err(EstimateError::InvalidInput);
        }
        let mut n = 0;
        let mut covariance = [[0.; MAX_OBS]; MAX_OBS];
        let mut residual = [0.; MAX_OBS];
        for i in 0..self.dimension {
            if self.downweighted[i] {
                continue;
            }
            residual[n] = self.residual[i];
            for (j, k) in (0..self.dimension)
                .filter(|&k| !self.downweighted[k])
                .enumerate()
            {
                covariance[n][j] = self.covariance[i][k];
            }
            n += 1;
        }
        if n == 0 {
            return Ok(None);
        }
        Ok(Some((quadratic(&covariance, residual, n)?, n)))
    }
}
