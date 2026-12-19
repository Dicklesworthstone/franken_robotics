//! Isolated, event-located analytic control for the coupled landing test.

use super::{Error, Laws, Map, Pair, Pairing, grazing};
use frob_algebra::{DenseMatrix, SignedPermOp};
use frob_contact::event::derivative::{Crossing, DerivativeConfig};
use frob_core::id::hash_blob;
use frob_core::qty::{Length, Ratio, Velocity};

const GRAVITY: f64 = 9.81;

/// A downward crossing in the (height, velocity) chart.
#[derive(Debug, Clone, Copy)]
pub struct Ball {
    pub restitution: Ratio,
    pub incoming: Velocity,
}

impl Ball {
    pub fn crossing(self) -> Result<Crossing, Error> {
        let v = self.incoming.value();
        if v >= 0. || !(0.0..=1.0).contains(&self.restitution.value()) {
            return Err(Error::Invalid("expected incoming ball and passive sole"));
        }
        DerivativeConfig::default()
            .crossing(0., &[1., 0.], &[v, -GRAVITY], 1., 1.)
            .map_err(|_| Error::Invalid("invalid bouncing guard"))
    }

    fn derivative(self, crossing: &Crossing) -> Result<Option<DenseMatrix>, Error> {
        let r = self.restitution.value();
        let after = [-r * self.incoming.value(), -GRAVITY];
        let mut reset = DenseMatrix::identity(2);
        reset.set(1, 1, -r);
        crossing
            .saltation(&reset, &[0.; 2], &after)
            .map_err(|_| Error::Invalid("invalid bounce derivative"))
    }

    pub fn matrix(self) -> Result<Option<DenseMatrix>, Error> {
        self.derivative(&self.crossing()?)
    }

    /// Locate the altered event in free flight, apply the physical
    /// restitution law, and flow back to the nominal clock. Rationalize
    /// the quadratic root so tiny height changes retain their sign.
    pub fn relocated(self, dy: Length, dv: Velocity) -> Result<(Length, Velocity), Error> {
        self.crossing()?;
        let v = self.incoming.value() + dv.value();
        let discriminant = v * v + 2. * GRAVITY * dy.value();
        if v >= 0. || discriminant <= 0. || !discriminant.is_finite() {
            return Err(Error::Invalid("perturbed impact lost its transversal root"));
        }
        let denominator = discriminant.sqrt() - v;
        let dt = 2. * dy.value() / denominator;
        if !denominator.is_finite() || !dt.is_finite() || (dt == 0. && dy.value() != 0.) {
            return Err(Error::Invalid("unresolvable impact time"));
        }
        let r = self.restitution.value();
        let post = -r * (v - GRAVITY * dt);
        let y = -post * dt - 0.5 * GRAVITY * dt * dt;
        let vel = -r * dv.value() + (1. + r) * GRAVITY * dt;
        if !y.is_finite() || !vel.is_finite() {
            return Err(Error::Invalid("invalid perturbed bounce"));
        }
        Ok((Length::new(y), Velocity::new(vel)))
    }

    fn block(self, i: usize, event: &Crossing) -> Result<Map, Error> {
        let small = self
            .derivative(event)?
            .ok_or(Error::Invalid("grazing ball"))?;
        let mut jacobian = DenseMatrix::identity(4);
        for r in 0..2 {
            for c in 0..2 {
                jacobian.set(2 * i + r, 2 * i + c, small.get(r, c));
            }
        }
        Ok(Map {
            jacobian,
            correction: None,
        })
    }

    fn jump(self, i: usize, direction: &[f64]) -> Result<Vec<f64>, Error> {
        let mut change = direction.to_owned();
        let (y, v) =
            self.relocated(Length::new(change[2 * i]), Velocity::new(change[2 * i + 1]))?;
        change[2 * i] = y.value();
        change[2 * i + 1] = v.value();
        Ok(change)
    }
}

/// Both single-foot event classes for the swap generator. Each image
/// starts at its source speed. Only the sole card changes in the control.
pub fn two_feet(feet: [Ball; 2], laws: Laws) -> Result<[Pair; 2], Error> {
    let names = ["left", "right"];
    let swap = SignedPermOp::new(vec![2, 3, 0, 1], vec![1; 4])?;
    let check = |i: usize| -> Result<Pair, Error> {
        let j = 1 - i;
        let source = feet[i];
        let mut image = source;
        if laws == Laws::LeaveInPlace {
            image.restitution = feet[j].restitution;
        }
        let a = source.crossing()?;
        let b = image.crossing()?;
        let verdict = if let Some(flag) = grazing(&a, &b) {
            flag
        } else {
            let mut dv = [0.; 4];
            dv[2 * i + 1] = 0.01f64.min(-source.incoming.value() / 2.);
            Pairing {
                action: &swap,
                scale: &[1.; 4],
                source: &source.block(i, &a)?,
                image: &image.block(j, &b)?,
            }
            .measure(&dv, |d| source.jump(i, d), |d| image.jump(j, d))?
        };
        Ok(Pair {
            generator: "m_lr",
            source: names[i],
            image: names[j],
            source_law: hash_blob(&source.restitution.value().to_le_bytes()),
            image_law: hash_blob(&image.restitution.value().to_le_bytes()),
            original_norm: Ratio::new(a.transversality_norm()),
            image_norm: Ratio::new(b.transversality_norm()),
            verdict,
        })
    };
    Ok([check(0)?, check(1)?])
}
