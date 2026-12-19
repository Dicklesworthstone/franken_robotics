//! Factor a diagonal Gaussian through the unsigned action orbits.
//! Scale is shared on each orbit. Innovations never are.

use super::{Axis, Error, Result, SignedPermOp, Subgroup};
use frob_core::addr::WorldAddr;

#[derive(Clone, Debug)]
pub(super) struct Law {
    axes: Vec<Axis>,
    pub(super) logs: Vec<f64>,
    orbit: Vec<usize>,
}

impl Law {
    pub(super) fn new(group: &Subgroup, actions: &[SignedPermOp], axes: &[Axis]) -> Result<Self> {
        if axes.is_empty() || axes.iter().any(|a| !a.valid()) {
            return Err(Error::Invalid("invalid action law"));
        }
        let mut representative: Vec<usize> = (0..axes.len()).collect();
        for (&element, op) in group.elements().iter().zip(actions) {
            if op.perm.len() != axes.len() {
                return Err(Error::Invalid("action law does not match the motor count"));
            }
            for (channel, &image) in op.perm.iter().enumerate() {
                if axes[channel].signed(op.signs[channel]) != axes[image] {
                    return Err(Error::ActionLaw { channel, element });
                }
                // All elements, not just generators, occur exactly once.
                representative[channel] = representative[channel].min(image);
            }
        }
        let mut logs = Vec::new();
        let mut orbit = vec![0; axes.len()];
        for (channel, &first) in representative.iter().enumerate() {
            if channel == first {
                orbit[channel] = logs.len();
                logs.push(axes[first].sigma.ln());
            } else {
                orbit[channel] = orbit[first];
            }
        }
        Ok(Self {
            axes: axes.to_vec(),
            logs,
            orbit,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Gaussian<'a> {
    pub(super) mean: Vec<f64>,
    pub(super) law: &'a Law,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub latent: Vec<f64>,
    pub limited: Vec<f64>,
}

impl Gaussian<'_> {
    #[must_use]
    pub fn mean(&self) -> &[f64] {
        &self.mean
    }

    #[must_use]
    pub fn log_sigma(&self, channel: usize) -> Option<f64> {
        self.law.orbit.get(channel).map(|&i| self.law.logs[i])
    }

    pub fn sample(&self, world: WorldAddr, tick: u64) -> Result<Sample> {
        let mut latent = vec![0.; self.mean.len()];
        crate::policy::innovations(world, tick, &mut latent)
            .map_err(|_| Error::Invalid("invalid action stream"))?;
        let mut limited = Vec::with_capacity(latent.len());
        for ((x, mean), axis) in latent.iter_mut().zip(&self.mean).zip(&self.law.axes) {
            *x = axis.sigma * *x + mean;
            if !x.is_finite() {
                return Err(Error::Invalid("nonfinite latent action"));
            }
            limited.push(x.clamp(axis.lower, axis.upper));
        }
        Ok(Sample { latent, limited })
    }
}
