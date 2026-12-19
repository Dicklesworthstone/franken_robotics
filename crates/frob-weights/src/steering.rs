//! Offline imitation learning for the kitchen steering experiment.
//! One observed clip feeds all three optimizers. The fourth policy (paired
//! inference) uses the raw checkpoint and never receives a training update.

use std::time::{Duration, Instant};

use crate::linalg::Matrix;
use crate::project::ackermann::CONTEXT;
use crate::safetensors::{SafeTensorsArchive, TensorData};
use crate::xray::{Activation, DenseLayer, MlpHead};
use crate::{TensorDtype, WeightsError};

#[cfg(feature = "offline-orbit")]
pub mod orbit;

const WIDTH: usize = 16;
const PARITY: [f64; 3] = [-1., 1., 1.];
const EPOCHS: usize = 12;
pub const CLIP_LENGTH: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Example {
    pub lateral_m: f64,
    pub forward_mps: f64,
    /// [steering angle in radians, throttle, brake]
    pub action: [f64; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arm {
    Raw,
    Augment,
    Tied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FitCost {
    pub arm: Arm,
    pub mirrored_examples: usize,
    pub forwards: usize,
    pub backwards: usize,
    /// Optimizer wall time only. Acquisition and evaluation belong to the caller.
    pub elapsed: Duration,
}

/// Initialize once per seed, then continue on successive disjoint clips.
#[derive(Debug, Clone)]
pub struct SteeringFit {
    heads: [MlpHead; 3],
    transitions: usize,
}

fn layer(name: &str, rows: usize, cols: usize, activation: Activation) -> DenseLayer {
    DenseLayer {
        name: name.into(),
        weight: Matrix::zeros(rows, cols),
        bias: vec![0.; rows],
        activation,
    }
}

fn blank() -> MlpHead {
    MlpHead {
        layers: vec![
            layer("hidden.weight", WIDTH, 2, Activation::Tanh),
            layer("output.weight", 3, WIDTH, Activation::Linear),
        ],
    }
}

// Apply (I + g)/2 to both linear maps and both biases. Hidden units carry
// the swap representation, which commutes with elementwise tanh.
fn tie(head: &mut MlpHead) {
    let project = |pair: &mut [f64], i: usize, j: usize, sign: f64| {
        let m = (pair[i] + sign * pair[j]) * 0.5;
        pair[i] = m;
        pair[j] = sign * m;
    };
    let (first, last) = head.layers.split_at_mut(1);
    let hidden = &mut first[0];
    let output = &mut last[0];
    for j in (0..WIDTH).step_by(2) {
        project(&mut hidden.bias, j, j + 1, 1.);
        project(&mut hidden.weight.data, 2 * j, 2 * j + 2, -1.);
        project(&mut hidden.weight.data, 2 * j + 1, 2 * j + 3, 1.);
        for (k, sign) in PARITY.into_iter().enumerate() {
            let i = WIDTH * k + j;
            project(&mut output.weight.data, i, i + 1, sign);
        }
    }
    output.bias[0] = 0.;
}

fn backward(head: &MlpHead, grad: &mut MlpHead, x: [f64; 2], h: &[f64], delta: [f64; 3]) {
    let (first, last) = grad.layers.split_at_mut(1);
    let hidden = &mut first[0];
    let output = &mut last[0];
    for (b, d) in output.bias.iter_mut().zip(delta) {
        *b += d;
    }
    for (j, &value) in h.iter().enumerate() {
        let mut dh = 0.;
        for (k, d) in delta.into_iter().enumerate() {
            let i = k * WIDTH + j;
            output.weight.data[i] += d * value;
            dh += d * head.layers[1].weight.data[i];
        }
        let dz = dh * (1. - value * value);
        hidden.bias[j] += dz;
        hidden.weight.data[2 * j] += dz * x[0];
        hidden.weight.data[2 * j + 1] += dz * x[1];
    }
}

fn step(head: &mut MlpHead, arm: Arm, clip: &[Example; CLIP_LENGTH]) -> Result<(), WeightsError> {
    let mut grad = blank();
    for ex in clip {
        let x = [ex.lateral_m, ex.forward_mps];
        let (a, taps) = head.forward_with_taps(&x)?;
        let mut da = std::array::from_fn(|k| a[k] - ex.action[k]);
        if arm == Arm::Augment {
            let gx = [-x[0], x[1]];
            let (b, reflected) = head.forward_with_taps(&gx)?;
            // Average the two supervised losses, then differentiate
            // 0.1 ||a - S b||² through both branches of the same head.
            let db = std::array::from_fn(|k| {
                let s = PARITY[k];
                let r = a[k] - s * b[k];
                da[k] = da[k] / 2. + 0.2 * r;
                (b[k] - s * ex.action[k]) / 2. - 0.2 * s * r
            });
            backward(head, &mut grad, gx, &reflected[0], db);
        }
        backward(head, &mut grad, x, &taps[0], da);
    }
    for (w, g) in head.layers.iter_mut().zip(grad.layers) {
        let params = w.weight.data.iter_mut().chain(&mut w.bias);
        for (p, d) in params.zip(g.weight.data.into_iter().chain(g.bias)) {
            *p -= 0.09 * d / CLIP_LENGTH as f64;
            if !p.is_finite() {
                return Err(WeightsError::NonFinite {
                    context: "steering optimizer".into(),
                });
            }
        }
    }
    if arm == Arm::Tied {
        tie(head);
    }
    Ok(())
}

impl SteeringFit {
    pub fn new(mut seed: u32) -> Self {
        // Match steering_policy.ts::initial including the draw order and
        // unsigned wraparound. The biases start at zero and consume no draws.
        let mut raw = blank();
        for layer in &mut raw.layers {
            let scale = (6. / (layer.weight.rows + layer.weight.cols) as f64).sqrt();
            for w in &mut layer.weight.data {
                seed = seed.wrapping_add(0x9e3779b9);
                let z = (seed ^ (seed >> 16)).wrapping_mul(0x21f0aaad);
                let z = (z ^ (z >> 15)).wrapping_mul(0x735a2d97);
                *w = (f64::from(z ^ (z >> 15)) / 2147483648. - 1.) * scale;
            }
        }
        let mut tied = raw.clone();
        tie(&mut tied);
        Self {
            heads: [raw.clone(), raw, tied],
            transitions: 0,
        }
    }

    pub fn transitions(&self) -> usize {
        self.transitions
    }

    /// Only a supervisor that verified every tick of the clip may supply CONTEXT.
    /// A failed update leaves *all* arms and the experience counter untouched.
    pub fn train(
        &mut self,
        context: Option<&str>,
        clip: &[Example; CLIP_LENGTH],
    ) -> Result<[FitCost; 3], WeightsError> {
        if context != Some(CONTEXT) {
            return Err(WeightsError::SymmetrizationUnsupported {
                reason: "chiral-channel",
                pointer: "/context".into(),
                observed: context.unwrap_or("unknown").into(),
                required: CONTEXT.into(),
            });
        }
        if clip.iter().any(|e| {
            !e.lateral_m.is_finite()
                || !e.forward_mps.is_finite()
                || e.forward_mps < 0.
                || e.action.iter().any(|x| !x.is_finite())
        }) {
            return Err(WeightsError::NonFinite {
                context: "steering demonstration".into(),
            });
        }
        let mut next = self.heads.clone();
        let mut costs = [Arm::Raw, Arm::Augment, Arm::Tied].map(|arm| {
            let mirrored_examples = if arm == Arm::Augment { CLIP_LENGTH } else { 0 };
            let passes = EPOCHS * (CLIP_LENGTH + mirrored_examples);
            FitCost {
                arm,
                mirrored_examples,
                forwards: passes,
                backwards: passes,
                elapsed: Duration::ZERO,
            }
        });
        for (head, cost) in next.iter_mut().zip(&mut costs) {
            let start = Instant::now();
            for _ in 0..EPOCHS {
                step(head, cost.arm, clip)?;
            }
            cost.elapsed = start.elapsed();
        }
        self.heads = next;
        self.transitions += CLIP_LENGTH;
        Ok(costs)
    }

    /// Return the actually selected arm along with the policy. The tied policy
    /// disengages on the first unverified tick, using the same seed and prefix.
    pub fn policy(&self, arm: Arm, context: Option<&str>) -> (Arm, &MlpHead) {
        match arm {
            Arm::Tied if context != Some(CONTEXT) => (Arm::Raw, &self.heads[0]),
            _ => (arm, &self.heads[arm as usize]),
        }
    }

    /// Use the exact named layout accepted by weights.xray and weights.eval.
    pub fn checkpoint(&self, arm: Arm) -> Result<SafeTensorsArchive, WeightsError> {
        archive(&self.heads[arm as usize])
    }
}

fn archive(head: &MlpHead) -> Result<SafeTensorsArchive, WeightsError> {
    let mut archive = SafeTensorsArchive {
        metadata: Default::default(),
        tensors: Default::default(),
    };
    for layer in &head.layers {
        let w = &layer.weight;
        archive.tensors.insert(
            layer.name.clone(),
            TensorData::from_f64(vec![w.rows, w.cols], &w.data, TensorDtype::F64)?,
        );
        archive.tensors.insert(
            layer.name.replace(".weight", ".bias"),
            TensorData::from_f64(vec![w.rows], &layer.bias, TensorDtype::F64)?,
        );
    }
    Ok(archive)
}
