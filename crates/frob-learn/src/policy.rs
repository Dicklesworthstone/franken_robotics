//! Pure-Rust deterministic 2-layer `tanh` MLP and linear policies emitting `Proposed<TorqueCmd>`.

use std::fmt;

use frob_control::PdGains;
use frob_core::m1_contracts::{Proposed, TorqueCmd};

pub mod augmentation;
#[cfg(feature = "frontier-equivariant")]
pub mod equivariant;
pub mod orbit;

/// Parameterization of the policy, independent of its inference layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetKind {
    Mlp,
    #[cfg(feature = "frontier-equivariant")]
    Equivariant,
}

/// One independent Philox counter per channel. Each pair of open-interval
/// uniforms supplies a Box-Muller variate. All paired arms share the
/// address law regardless of how their means are parameterized.
fn innovations(
    world: frob_core::addr::WorldAddr,
    tick: u64,
    out: &mut [f64],
) -> Result<(), augmentation::Error> {
    use augmentation::Error;
    use frob_core::{
        addr::block,
        streams::{ACTION_SAMPLING, key},
    };
    let address = key::by_engine(world, ACTION_SAMPLING, 0, tick)
        .map_err(|_| Error::Invalid("invalid action stream"))?;
    for (i, x) in out.iter_mut().enumerate() {
        let part = u32::try_from(i).map_err(|_| Error::Invalid("action index overflow"))?;
        let channel = address
            .part(part)
            .ok_or(Error::Invalid("action part overflow"))?;
        let [a, b, c, d] = block(channel);
        let uniform = |hi: u32, lo: u32| {
            let u = (u64::from(hi) << 20) | u64::from(lo >> 12);
            (u as f64 + 0.5) / 4_503_599_627_370_496.
        };
        *x = (-2. * uniform(a, b).ln()).sqrt() * (std::f64::consts::TAU * uniform(c, d)).cos();
    }
    Ok(())
}

/// Policy construction or evaluation error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    DimensionMismatch { expected: usize, observed: usize },
    NonFiniteValue,
}

impl fmt::Display for PolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DimensionMismatch { expected, observed } => {
                write!(
                    f,
                    "policy dimension mismatch: expected {expected}, observed {observed}"
                )
            }
            Self::NonFiniteValue => f.write_str("policy encountered non-finite weight or input"),
        }
    }
}

impl std::error::Error for PolicyError {}

/// Deterministic linear policy `u = W * obs + b`, optionally combined with PD baseline gains.
#[derive(Debug, Clone, PartialEq)]
pub struct LinearPolicy {
    pub in_dim: usize,
    pub out_dim: usize,
    /// Row-major `out_dim x in_dim` weight matrix.
    pub weights: Vec<f64>,
    pub bias: Vec<f64>,
}

impl LinearPolicy {
    /// Validate dimensions and construct a `LinearPolicy`.
    pub fn new(
        in_dim: usize,
        out_dim: usize,
        weights: Vec<f64>,
        bias: Vec<f64>,
    ) -> Result<Self, PolicyError> {
        let expected_w = in_dim.saturating_mul(out_dim);
        if weights.len() != expected_w {
            return Err(PolicyError::DimensionMismatch {
                expected: expected_w,
                observed: weights.len(),
            });
        }
        if bias.len() != out_dim {
            return Err(PolicyError::DimensionMismatch {
                expected: out_dim,
                observed: bias.len(),
            });
        }
        if weights.iter().any(|v| !v.is_finite()) || bias.iter().any(|v| !v.is_finite()) {
            return Err(PolicyError::NonFiniteValue);
        }
        Ok(Self {
            in_dim,
            out_dim,
            weights,
            bias,
        })
    }

    /// Build a diagonal PD linear policy acting on `[q_err_0..n, qd_err_0..n]`.
    pub fn from_pd_gains(gains: &[PdGains]) -> Result<Self, PolicyError> {
        let out_dim = gains.len();
        let in_dim = out_dim
            .checked_mul(2)
            .ok_or(PolicyError::DimensionMismatch {
                expected: usize::MAX,
                observed: out_dim,
            })?;
        let weight_count = out_dim
            .checked_mul(in_dim)
            .ok_or(PolicyError::DimensionMismatch {
                expected: usize::MAX,
                observed: out_dim,
            })?;
        let mut weights = vec![0.0; weight_count];
        for (i, g) in gains.iter().enumerate() {
            weights[i * in_dim + i] = g.kp;
            weights[i * in_dim + out_dim + i] = g.kd;
        }
        Self::new(in_dim, out_dim, weights, vec![0.0; out_dim])
    }

    /// Evaluate an affine readout without assigning actuator semantics.
    pub fn forward(&self, obs: &[f64]) -> Result<Vec<f64>, PolicyError> {
        let expected = self.in_dim.saturating_mul(self.out_dim);
        if self.weights.len() != expected || self.bias.len() != self.out_dim {
            let (expected, observed) = if self.weights.len() != expected {
                (expected, self.weights.len())
            } else {
                (self.out_dim, self.bias.len())
            };
            return Err(PolicyError::DimensionMismatch { expected, observed });
        }
        if obs.len() != self.in_dim {
            return Err(PolicyError::DimensionMismatch {
                expected: self.in_dim,
                observed: obs.len(),
            });
        }
        if obs.iter().any(|v| !v.is_finite()) {
            return Err(PolicyError::NonFiniteValue);
        }
        let mut out = Vec::with_capacity(self.out_dim);
        for row in 0..self.out_dim {
            let mut acc = self.bias[row];
            let base = row * self.in_dim;
            for (col, &v) in obs.iter().enumerate() {
                acc += self.weights[base + col] * v;
            }
            if !acc.is_finite() {
                return Err(PolicyError::NonFiniteValue);
            }
            out.push(acc);
        }
        Ok(out)
    }

    /// Only for torque-labelled readouts. This is an untrusted proposal.
    pub fn propose_torques(
        &self,
        obs: &[f64],
        tick: u64,
    ) -> Result<Proposed<TorqueCmd>, PolicyError> {
        Ok(Proposed::new(TorqueCmd {
            torques_nm: self.forward(obs)?,
            tick,
        }))
    }
}

/// Deterministic 2-layer `tanh` MLP policy: `h = tanh(W1 * obs + b1)`, `u = W2 * h + b2`.
#[derive(Debug, Clone, PartialEq)]
pub struct MlpPolicy {
    pub in_dim: usize,
    pub hidden_dim: usize,
    pub out_dim: usize,
    /// Row-major `hidden_dim x in_dim`.
    pub w1: Vec<f64>,
    pub b1: Vec<f64>,
    /// Row-major `out_dim x hidden_dim`.
    pub w2: Vec<f64>,
    pub b2: Vec<f64>,
    /// Optional symmetric output scaling factor (`action_scale * tanh(u)` when `bounded`).
    pub action_scale: f64,
    pub bounded_output: bool,
}

impl MlpPolicy {
    /// Validate dimensions and construct a 2-layer `tanh` MLP policy.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        in_dim: usize,
        hidden_dim: usize,
        out_dim: usize,
        w1: Vec<f64>,
        b1: Vec<f64>,
        w2: Vec<f64>,
        b2: Vec<f64>,
        action_scale: f64,
        bounded_output: bool,
    ) -> Result<Self, PolicyError> {
        if w1.len() != hidden_dim.saturating_mul(in_dim) {
            return Err(PolicyError::DimensionMismatch {
                expected: hidden_dim.saturating_mul(in_dim),
                observed: w1.len(),
            });
        }
        if b1.len() != hidden_dim {
            return Err(PolicyError::DimensionMismatch {
                expected: hidden_dim,
                observed: b1.len(),
            });
        }
        if w2.len() != out_dim.saturating_mul(hidden_dim) {
            return Err(PolicyError::DimensionMismatch {
                expected: out_dim.saturating_mul(hidden_dim),
                observed: w2.len(),
            });
        }
        if b2.len() != out_dim {
            return Err(PolicyError::DimensionMismatch {
                expected: out_dim,
                observed: b2.len(),
            });
        }
        let finite = action_scale.is_finite()
            && w1.iter().all(|v| v.is_finite())
            && b1.iter().all(|v| v.is_finite())
            && w2.iter().all(|v| v.is_finite())
            && b2.iter().all(|v| v.is_finite());
        if !finite {
            return Err(PolicyError::NonFiniteValue);
        }
        Ok(Self {
            in_dim,
            hidden_dim,
            out_dim,
            w1,
            b1,
            w2,
            b2,
            action_scale,
            bounded_output,
        })
    }

    /// Evaluate 2-layer `tanh` MLP forward pass, returning raw dimensionless actions.
    pub fn forward(&self, obs: &[f64]) -> Result<Vec<f64>, PolicyError> {
        self.forward_cached(obs).map(|(_, output)| output)
    }

    // PPO reverses the same arithmetic used at collection. Recomputing
    // hidden units by a different kernel can change a frozen log density.
    fn forward_cached(&self, obs: &[f64]) -> Result<(Vec<f64>, Vec<f64>), PolicyError> {
        let expected_w1 =
            self.hidden_dim
                .checked_mul(self.in_dim)
                .ok_or(PolicyError::DimensionMismatch {
                    expected: usize::MAX,
                    observed: self.w1.len(),
                })?;
        if self.w1.len() != expected_w1 {
            return Err(PolicyError::DimensionMismatch {
                expected: expected_w1,
                observed: self.w1.len(),
            });
        }
        if self.b1.len() != self.hidden_dim {
            return Err(PolicyError::DimensionMismatch {
                expected: self.hidden_dim,
                observed: self.b1.len(),
            });
        }
        let expected_w2 =
            self.out_dim
                .checked_mul(self.hidden_dim)
                .ok_or(PolicyError::DimensionMismatch {
                    expected: usize::MAX,
                    observed: self.w2.len(),
                })?;
        if self.w2.len() != expected_w2 {
            return Err(PolicyError::DimensionMismatch {
                expected: expected_w2,
                observed: self.w2.len(),
            });
        }
        if self.b2.len() != self.out_dim {
            return Err(PolicyError::DimensionMismatch {
                expected: self.out_dim,
                observed: self.b2.len(),
            });
        }
        if obs.len() != self.in_dim {
            return Err(PolicyError::DimensionMismatch {
                expected: self.in_dim,
                observed: obs.len(),
            });
        }
        if !self.action_scale.is_finite()
            || obs.iter().any(|v| !v.is_finite())
            || self.w1.iter().any(|v| !v.is_finite())
            || self.b1.iter().any(|v| !v.is_finite())
            || self.w2.iter().any(|v| !v.is_finite())
            || self.b2.iter().any(|v| !v.is_finite())
        {
            return Err(PolicyError::NonFiniteValue);
        }
        let mut hidden = Vec::with_capacity(self.hidden_dim);
        for h in 0..self.hidden_dim {
            let mut acc = self.b1[h];
            let base = h * self.in_dim;
            for c in 0..self.in_dim {
                acc += self.w1[base + c] * obs[c];
            }
            if acc.is_nan() {
                return Err(PolicyError::NonFiniteValue);
            }
            hidden.push(acc.tanh());
        }
        let mut out = Vec::with_capacity(self.out_dim);
        for o in 0..self.out_dim {
            let mut acc = self.b2[o];
            let base = o * self.hidden_dim;
            for h in 0..self.hidden_dim {
                acc += self.w2[base + h] * hidden[h];
            }
            let val = if self.bounded_output {
                if acc.is_nan() {
                    return Err(PolicyError::NonFiniteValue);
                }
                self.action_scale * acc.tanh()
            } else {
                self.action_scale * acc
            };
            if !val.is_finite() {
                return Err(PolicyError::NonFiniteValue);
            }
            out.push(val);
        }
        Ok((hidden, out))
    }

    /// Evaluate MLP forward pass and emit untrusted `Proposed<TorqueCmd>` for downstream shielding.
    pub fn propose_torques(
        &self,
        obs: &[f64],
        tick: u64,
    ) -> Result<Proposed<TorqueCmd>, PolicyError> {
        let torques_nm = self.forward(obs)?;
        Ok(Proposed::new(TorqueCmd { torques_nm, tick }))
    }
}
