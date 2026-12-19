//! Crossing data shared by impact derivatives and symmetry transport
//! (N22a-33, N22b-40). The normal and both flows use the same SI chart.
//! Only a located, isolated event can use the single-guard formula.

use frob_algebra::DenseMatrix;

/// The common DESIGN grazing cutoff. The guard's physical scale and
/// the model clock belong to the event, never to the consumer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DerivativeConfig {
    pub tau_graze: f64,
}

impl Default for DerivativeConfig {
    fn default() -> Self {
        Self { tau_graze: 1e-2 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Shape,
    InvalidScale,
    InvalidThreshold,
    NonFinite,
    BelowResolution,
}

/// Immutable crossing record. Storing the pre-event flow prevents
/// evaluating a saltation numerator with an unrelated denominator.
#[derive(Debug, Clone, PartialEq)]
pub struct Crossing {
    normal: Vec<f64>,
    before: Vec<f64>,
    speed_parts: Vec<f64>,
    speed: f64,
    norm: f64,
    threshold: f64,
}

// A near-cancelling sum can otherwise turn exact tangency into a
// crossing of order one merely by permuting the feet. FastTwoSum
// retains each discarded low part in an expansion, smallest first.
fn accumulate(parts: &mut Vec<f64>, mut x: f64) -> Result<(), Error> {
    if !x.is_finite() {
        return Err(Error::NonFinite);
    }
    let mut kept = 0;
    for i in 0..parts.len() {
        let mut y = parts[i];
        if x.abs() < y.abs() {
            std::mem::swap(&mut x, &mut y);
        }
        let high = x + y;
        if !high.is_finite() {
            return Err(Error::NonFinite);
        }
        let low = y - (high - x);
        if low != 0. {
            parts[kept] = low;
            kept += 1;
        }
        x = high;
    }
    parts.truncate(kept);
    if x != 0. {
        parts.push(x);
    }
    Ok(())
}

// Exponent of the least significant one of a finite nonzero binary64.
// A product may be normal while the low part needed for cancellation
// lies below even the smallest subnormal. Do not discard those bits.
fn last_bit(x: f64) -> i32 {
    let bits = x.to_bits();
    let biased = ((bits >> 52) & 0x7ff) as i32;
    let mantissa = (bits & ((1u64 << 52) - 1)) | (u64::from(biased != 0) << 52);
    biased.max(1) - 1023 - 52 + mantissa.trailing_zeros() as i32
}

fn product(parts: &mut Vec<f64>, x: f64, y: f64) -> Result<(), Error> {
    let p = x * y;
    if !p.is_finite() {
        return Err(Error::NonFinite);
    }
    if x != 0. && y != 0. && last_bit(x) + last_bit(y) < -1074 {
        return Err(Error::BelowResolution);
    }
    accumulate(parts, x.mul_add(y, -p))?;
    accumulate(parts, p)
}

impl DerivativeConfig {
    /// Record D_t γ + D_x γ f⁻ with the declared model clock and
    /// guard scales. A clock guard can have a zero spatial gradient.
    pub fn crossing(
        self,
        dg_t: f64,
        dg_x: &[f64],
        before: &[f64],
        guard_scale: f64,
        time_scale: f64,
    ) -> Result<Crossing, Error> {
        if dg_x.is_empty() || dg_x.len() != before.len() {
            return Err(Error::Shape);
        }
        if !self.tau_graze.is_finite() || self.tau_graze < Self::default().tau_graze {
            return Err(Error::InvalidThreshold);
        }
        if [guard_scale, time_scale]
            .iter()
            .any(|&s| !s.is_finite() || s <= 0.)
        {
            return Err(Error::InvalidScale);
        }
        let mut parts = Vec::new();
        accumulate(&mut parts, dg_t)?;
        for (&n, &v) in dg_x.iter().zip(before) {
            product(&mut parts, n, v)?;
        }
        let speed: f64 = parts.iter().sum();
        let displacement = speed.abs() * time_scale;
        if speed != 0. && displacement.abs() < f64::MIN_POSITIVE {
            return Err(Error::BelowResolution);
        }
        let norm = displacement / guard_scale;
        if !speed.is_finite() || !norm.is_finite() {
            return Err(Error::NonFinite);
        }
        Ok(Crossing {
            normal: dg_x.to_owned(),
            before: before.to_owned(),
            speed_parts: parts,
            speed,
            norm,
            threshold: self.tau_graze,
        })
    }
}

impl Crossing {
    #[must_use]
    pub const fn transversality(&self) -> f64 {
        self.speed
    }

    #[must_use]
    pub const fn transversality_norm(&self) -> f64 {
        self.norm
    }

    #[must_use]
    pub const fn grazing(&self) -> bool {
        self.norm < self.threshold
    }

    /// Reference formula, including the explicit time derivative of
    /// the reset. A grazing record never yields a matrix. The caller
    /// is responsible for event selection and independent validation.
    pub fn saltation(
        &self,
        reset_x: &DenseMatrix,
        reset_t: &[f64],
        after: &[f64],
    ) -> Result<Option<DenseMatrix>, Error> {
        if self.grazing() {
            return Ok(None);
        }
        let (m, n) = (reset_x.rows(), reset_x.cols());
        if m == 0 || m != after.len() || reset_t.len() != m || self.normal.len() != n {
            return Err(Error::Shape);
        }
        let mut out = reset_x.clone();
        let (mut jump, mut numerator) = (Vec::new(), Vec::new());
        for i in 0..m {
            jump.clear();
            accumulate(&mut jump, after[i])?;
            accumulate(&mut jump, -reset_t[i])?;
            for (j, &v) in self.before.iter().enumerate() {
                product(&mut jump, -reset_x.get(i, j), v)?;
            }
            for (j, &normal) in self.normal.iter().enumerate() {
                // Form one numerator before division. Rounding the
                // jump first can lose the entire answer against DR.
                numerator.clear();
                for &term in &self.speed_parts {
                    product(&mut numerator, term, reset_x.get(i, j))?;
                }
                for &term in &jump {
                    product(&mut numerator, term, normal)?;
                }
                let x = numerator.iter().sum::<f64>() / self.speed;
                if !x.is_finite() {
                    return Err(Error::NonFinite);
                }
                out.set(i, j, x);
            }
        }
        Ok(Some(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_product_with_unrepresentable_remainder_is_refused() {
        let u = f64::from_bits(1);
        let y = 1. + 2f64.powi(-27);
        let x = f64::MIN_POSITIVE * y;
        let p = x * y;
        assert!(p.is_normal());
        assert_eq!(x.mul_add(y, -p), 0.);
        let n = [x, x, x, x, -p, -p, -p, -p];
        let v = [y, y, y, y, 1., 1., 1., 1.];
        assert_eq!(
            DerivativeConfig::default().crossing(-u, &n, &v, u, 1.),
            Err(Error::BelowResolution)
        );
    }

    #[test]
    fn cancelled_jumps_keep_the_small_terms() {
        let config = DerivativeConfig::default();
        let m = 2f64.powi(54);
        let g = config.crossing(0., &[1.], &[1.], 1., 1.).unwrap();
        let xi = g
            .saltation(&DenseMatrix::identity(1), &[m], &[m])
            .unwrap()
            .unwrap();
        assert_eq!(xi.get(0, 0), 0.);
        let reset = DenseMatrix::from_row_major(1, 1, vec![m]).unwrap();
        let xi = g.saltation(&reset, &[0.], &[1.]).unwrap().unwrap();
        assert_eq!(xi.get(0, 0), 1.);
        let g = config
            .crossing(0., &[0., 0., 0., 1.], &[1.; 4], 1., 1.)
            .unwrap();
        let reset = DenseMatrix::from_row_major(1, 4, vec![m, 1., -m, 0.]).unwrap();
        let xi = g.saltation(&reset, &[0.], &[1.]).unwrap().unwrap();
        assert_eq!(xi.get(0, 3), 0.);
    }

    #[test]
    fn cancellation_cannot_promote_tangency() {
        let config = DerivativeConfig::default();
        let m = 2f64.powi(54);
        for n in [[m, 1., -m, -1.], [1., -1., m, -m], [-1., -m, 1., m]] {
            let g = config.crossing(0., &n, &[1.; 4], 1., 1.).unwrap();
            assert_eq!(g.transversality(), 0.);
            assert!(g.grazing());
            let moving = config.crossing(0.1, &n, &[1.; 4], 1., 1.).unwrap();
            assert_eq!(moving.transversality(), 0.1);
            assert!(!moving.grazing());
        }
        // Multiplication rounds (1 + e)(1 - e) to one. Its product
        // correction cancels the explicit guard derivative exactly.
        let e = 2f64.powi(-30);
        let g = config
            .crossing(e * e, &[1. + e, -1.], &[1. - e, 1.], e * e, 1.)
            .unwrap();
        assert_eq!(g.transversality(), 0.);
        assert!(g.grazing());
    }

    #[test]
    fn clock_guard_moving_reset_and_grazing_cutoff() {
        let config = DerivativeConfig::default();
        let eye = DenseMatrix::identity(1);
        let clock = config.crossing(1., &[0.], &[5.], 1., 1.).unwrap();
        assert_eq!(
            clock.saltation(&eye, &[3.], &[9.]).unwrap(),
            Some(eye.clone())
        );
        let moving = config.crossing(-1., &[1.], &[5.], 2., 0.005).unwrap();
        assert_eq!(moving.transversality(), 4.);
        assert_eq!(moving.transversality_norm(), 0.01);
        assert!(!moving.grazing());
        assert_eq!(
            moving
                .saltation(&eye, &[3.], &[9.])
                .unwrap()
                .unwrap()
                .get(0, 0),
            1.25
        );
        let graze = config.crossing(-1., &[1.], &[5.], 4., 0.005).unwrap();
        assert!(graze.grazing());
        assert_eq!(graze.saltation(&eye, &[0.], &[9.]).unwrap(), None);
        assert_eq!(
            DerivativeConfig { tau_graze: 0. }.crossing(1., &[0.], &[0.], 1., 1.),
            Err(Error::InvalidThreshold)
        );
        assert_eq!(
            config.crossing(f64::NAN, &[1.], &[1.], 1., 1.),
            Err(Error::NonFinite)
        );
        assert_eq!(config.crossing(0., &[1.], &[], 1., 1.), Err(Error::Shape));
        assert_eq!(
            config.crossing(0., &[1.], &[1.], 0., 1.),
            Err(Error::InvalidScale)
        );
        assert_eq!(
            clock.saltation(&eye, &[0.], &[f64::NAN]),
            Err(Error::NonFinite)
        );
    }
}
