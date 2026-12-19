//! Free-coordinate affine layers and their adjoints. All hidden actions
//! permute *unsigned* regular coordinates, so pointwise tanh commutes.

use super::{Error, Gaussian, ObsGroup, Result, SignedPermOp, head::Law};
use frob_algebra::{DenseMatrix, EquivariantLinear, LayerCache, regular};
use std::sync::Arc;

type Reps = Vec<SignedPermOp>;

pub(super) fn hidden(group: &ObsGroup, copies: &[usize]) -> Result<Vec<Reps>> {
    let n = group.elements().elements().len();
    if copies.is_empty() || copies.len() > 16 || copies.iter().any(|&k| k == 0 || k > 1024 / n) {
        return Err(Error::Invalid(
            "expected 1..16 hidden layers of width 1..1024",
        ));
    }
    copies.iter().map(|&k| Ok(regular(group, k)?)).collect()
}

#[derive(Clone, Debug)]
pub struct Layer {
    operator: Arc<EquivariantLinear>,
    offset: usize,
    with_bias: bool,
}

impl Layer {
    #[must_use]
    pub fn operator(&self) -> &EquivariantLinear {
        &self.operator
    }

    #[must_use]
    pub fn weights(&self) -> usize {
        self.operator.parameter_count()
    }

    #[must_use]
    pub fn biases(&self) -> usize {
        if self.with_bias {
            self.operator.bias_count()
        } else {
            0
        }
    }

    fn end(&self) -> usize {
        self.offset + self.weights() + self.biases()
    }

    fn expand(&self, theta: &[f64]) -> Result<DenseLayer> {
        let mid = self.offset + self.weights();
        let w = self.operator.expand(&theta[self.offset..mid])?;
        let b = if self.with_bias {
            self.operator.expand_bias(&theta[mid..self.end()])?
        } else {
            vec![0.; w.rows()]
        };
        Ok(DenseLayer { w, b })
    }

    /// Apply the adjoint of the parameter expansion to a dense gradient.
    pub fn transpose(&self, weights: &DenseMatrix, bias: &[f64]) -> Result<Vec<f64>> {
        let mut out = self.operator.transpose(weights)?;
        if self.with_bias {
            out.extend(self.operator.transpose_bias(bias)?);
        } else if bias.len() != self.operator.output_dim() || !bias.iter().all(|x| x.is_finite()) {
            return Err(Error::Invalid("invalid disabled bias gradient"));
        }
        Ok(out)
    }
}

#[derive(Clone, Debug)]
pub struct Branch {
    layers: Vec<Layer>,
}

impl Branch {
    pub(super) fn new(
        cache: &mut LayerCache,
        group: &ObsGroup,
        inputs: &[SignedPermOp],
        hidden: &[Reps],
        outputs: &[SignedPermOp],
    ) -> Result<Self> {
        let mut layers = Vec::with_capacity(hidden.len() + 1);
        let mut from = inputs;
        let mut offset = 0;
        for to in hidden.iter().map(Vec::as_slice).chain([outputs]) {
            let layer = Layer {
                operator: cache.get_or_build(group, from, to)?,
                offset,
                with_bias: true,
            };
            offset = layer.end();
            layers.push(layer);
            from = to;
        }
        Ok(Self { layers })
    }

    pub(super) fn without_output_bias(&mut self) {
        if let Some(last) = self.layers.last_mut() {
            last.with_bias = false;
        }
    }

    #[must_use]
    pub fn count(&self) -> usize {
        self.layers.last().map_or(0, Layer::end)
    }

    #[must_use]
    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    pub(super) fn expand(&self, theta: &[f64]) -> Result<Vec<DenseLayer>> {
        if theta.len() != self.count() {
            return Err(Error::Invalid("branch parameter count mismatch"));
        }
        self.layers
            .iter()
            .map(|layer| layer.expand(theta))
            .collect()
    }
}

/// Weights and fixed-space bias for one optimizer step. No projection
/// or decomposition is needed on the forward path.
#[derive(Clone, Debug)]
pub struct DenseLayer {
    w: DenseMatrix,
    b: Vec<f64>,
}

impl DenseLayer {
    #[must_use]
    pub const fn weights(&self) -> &DenseMatrix {
        &self.w
    }
    #[must_use]
    pub fn bias(&self) -> &[f64] {
        &self.b
    }
}

fn forward(layers: &[DenseLayer], input: &[f64]) -> Result<Vec<f64>> {
    if !input.iter().all(|x| x.is_finite()) {
        return Err(Error::Invalid("nonfinite network input"));
    }
    let mut features = input.to_vec();
    for (i, layer) in layers.iter().enumerate() {
        features = layer.w.matvec(&features)?;
        for (x, b) in features.iter_mut().zip(&layer.b) {
            *x += b;
            if !x.is_finite() {
                return Err(Error::Invalid("nonfinite layer output"));
            }
            if i + 1 != layers.len() {
                *x = x.tanh();
            }
        }
    }
    Ok(features)
}

#[derive(Clone, Debug)]
pub struct Expanded {
    pub(super) actor: Vec<DenseLayer>,
    pub(super) critic: Vec<DenseLayer>,
    pub(super) law: Law,
}

impl Expanded {
    #[must_use]
    pub fn actor(&self) -> &[DenseLayer] {
        &self.actor
    }
    #[must_use]
    pub fn critic(&self) -> &[DenseLayer] {
        &self.critic
    }

    pub fn policy(&self, observations: &[f64]) -> Result<Gaussian<'_>> {
        Ok(Gaussian {
            mean: forward(&self.actor, observations)?,
            law: &self.law,
        })
    }

    pub fn value(&self, observations: &[f64]) -> Result<f64> {
        Ok(forward(&self.critic, observations)?[0])
    }
}
