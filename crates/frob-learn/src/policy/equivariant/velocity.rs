//! Adapter for the one-hidden-layer CPU optimizer. A PPO epoch returns
//! ordinary dense gradients. The Adam moments and clipping norm belong
//! to the independent isotypic coordinates, never to a projected dense
//! gradient or to redundant parameters.

use super::{Architecture, Axis, Branch, DenseLayer, ObsGroup};
use crate::policy::{
    MlpPolicy,
    augmentation::{ActorCritic, Error},
};
use frob_algebra::{DenseMatrix, SignedPermOp, regular};
use std::sync::Arc;

type Result<T> = std::result::Result<T, Error>;

pub(crate) fn shape(
    obs: &ObsGroup,
    axes: &[Axis],
    width: usize,
    fit_output_bias: bool,
) -> Result<Architecture> {
    let n = obs.elements().elements().len();
    if !width.is_multiple_of(n) {
        return Err(Error::Invalid(
            "hidden width must be divisible by the observation group order",
        ));
    }
    let architecture = Architecture::new(obs, obs, axes, &[width / n])?;
    Ok(if fit_output_bias {
        architecture
    } else {
        architecture.without_output_bias()
    })
}

fn transpose(branch: &Branch, grad: &MlpPolicy) -> Result<Vec<f64>> {
    let [lift, readout] = branch.layers() else {
        return Err(Error::Invalid("CPU velocity requires one hidden layer"));
    };
    let w1 = DenseMatrix::from_row_major(grad.hidden_dim, grad.in_dim, grad.w1.clone())?;
    let w2 = DenseMatrix::from_row_major(grad.out_dim, grad.hidden_dim, grad.w2.clone())?;
    let mut theta = lift.transpose(&w1, &grad.b1)?;
    theta.extend(readout.transpose(&w2, &grad.b2)?);
    Ok(theta)
}

pub(crate) fn pullback(shape: &Architecture, model: &ActorCritic) -> Result<Vec<f64>> {
    let mut out = transpose(shape.actor(), model.actor())?;
    out.extend(transpose(shape.critic(), model.critic())?);
    Ok(out)
}

fn row_major(w: &DenseMatrix) -> Vec<f64> {
    (0..w.rows())
        .flat_map(|r| (0..w.cols()).map(move |c| w.get(r, c)))
        .collect()
}

fn network(layers: &[DenseLayer]) -> Result<MlpPolicy> {
    let [lift, readout] = layers else {
        return Err(Error::Invalid("expected one hidden layer"));
    };
    Ok(MlpPolicy::new(
        lift.weights().cols(),
        lift.weights().rows(),
        readout.weights().rows(),
        row_major(lift.weights()),
        lift.bias().to_vec(),
        row_major(readout.weights()),
        readout.bias().to_vec(),
        1.,
        false,
    )?)
}

fn expand(shape: &Architecture, theta: &[f64]) -> Result<ActorCritic> {
    let expanded = shape.expand(theta)?;
    ActorCritic::new(network(expanded.actor())?, network(expanded.critic())?)
}

/// Test coefficients *within each orbit*. A single very large weight must
/// not hide an illegal sign or bias in a different orbit of the same layer.
fn intertwines(weights: &[f64], bias: &[f64], input: &SignedPermOp, output: &SignedPermOp) -> bool {
    let n = input.perm.len();
    let close = |x: f64, y: f64| {
        x.is_finite() && y.is_finite() && (x - y).abs() <= 16. * f64::EPSILON * x.abs().max(y.abs())
    };
    bias.len() == output.perm.len()
        && weights.len() == n * bias.len()
        && output.perm.iter().enumerate().all(|(i, &r)| {
            let sign = f64::from(output.signs[i]);
            close(bias[r], sign * bias[i])
                && input.perm.iter().enumerate().all(|(j, &c)| {
                    close(
                        weights[r * n + c],
                        sign * f64::from(input.signs[j]) * weights[i * n + j],
                    )
                })
        })
}

/// A serialized model has lost its private parameterization. Check both
/// dense affine maps directly, independently of the expansion and adjoint.
pub(crate) fn verify(shape: &Architecture, model: &ActorCritic) -> Result<()> {
    let group = &shape.observed;
    let gates = group.elements().elements();
    let width = shape.actor().layers()[0].operator().output_dim();
    let hidden = regular(group, width / gates.len())?;
    let scalar = SignedPermOp::identity(1);
    for (&g, h) in gates.iter().zip(&hidden) {
        let (observed, output) = group.channels(g)?;
        let (privileged, _) = shape.privileged.channels(g)?;
        for (net, input, action) in [
            (model.actor(), observed, output),
            (model.critic(), privileged, &scalar),
        ] {
            if !intertwines(&net.w1, &net.b1, input, h) || !intertwines(&net.w2, &net.b2, h, action)
            {
                return Err(Error::Invalid(
                    "weights are outside their declared symmetry subspace",
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn a_large_unrelated_weight_cannot_authorize_a_broken_orbit() {
    let lift = SignedPermOp::new(vec![1, 0], vec![1, 1]).unwrap();
    let input = SignedPermOp::identity(2);
    let legal = [1e100, 1., 1e100, 1.];
    assert!(intertwines(&legal, &[0.; 2], &input, &lift));
    assert!(!intertwines(&legal, &[0., 0.1], &input, &lift));
    assert!(!intertwines(
        &[1e100, 1., 1e100, -1.],
        &[0.; 2],
        &input,
        &lift
    ));
}

#[derive(Clone, Debug)]
pub(crate) struct Coordinates {
    shape: Arc<Architecture>,
    // The actual observation and command space admitted by the collector.
    // The explicit diagnostic is the only call site using a different
    // representation to define the basis.
    actual: ObsGroup,
    axes: Vec<Axis>,
    pub(crate) theta: Vec<f64>,
}

impl PartialEq for Coordinates {
    fn eq(&self, rhs: &Self) -> bool {
        self.actual == rhs.actual
            && self.axes == rhs.axes
            && self.shape.manifest() == rhs.shape.manifest()
            && self.shape.observed == rhs.shape.observed
            && self.theta == rhs.theta
    }
}

impl Coordinates {
    pub(crate) fn new(
        group: &ObsGroup,
        axes: &[Axis],
        initial: &ActorCritic,
        fit_output_bias: bool,
    ) -> Result<Self> {
        Self::initialize(group, group, axes, initial, fit_output_bias)
    }

    #[cfg(feature = "diagnostic-overrides")]
    pub(crate) fn diagnostic(
        actual: &ObsGroup,
        assumed: &ObsGroup,
        axes: &[Axis],
        initial: &ActorCritic,
        fit_output_bias: bool,
    ) -> Result<Self> {
        if actual.mechanical() != assumed.mechanical()
            || actual.elements().elements() != [0, 1]
            || assumed.elements().elements() != [0, 1, 2, 3]
            || actual.key().sensors.len() != assumed.key().sensors.len()
            || actual.channels(1)? != assumed.channels(1)?
        {
            return Err(Error::Invalid(
                "diagnostic requires a front-only lidar on the same D2 body",
            ));
        }
        Self::initialize(actual, assumed, axes, initial, fit_output_bias)
    }

    fn initialize(
        actual: &ObsGroup,
        group: &ObsGroup,
        axes: &[Axis],
        initial: &ActorCritic,
        fit_output_bias: bool,
    ) -> Result<Self> {
        let shape = shape(group, axes, initial.actor().hidden_dim, fit_output_bias)?;
        let mut theta = pullback(&shape, initial)?;
        // Orthogonal projection keeps 1/order of a centered isotropic
        // weight draw's expected squared norm between regular features
        // and any ordered input. Restore the original fan-in variance.
        let factor = (group.elements().elements().len() as f64).sqrt();
        for x in &mut theta {
            *x *= factor;
        }
        Ok(Self {
            shape: Arc::new(shape),
            actual: actual.clone(),
            axes: axes.to_vec(),
            theta,
        })
    }

    pub(crate) fn validate(&self, group: &ObsGroup, kept: &[usize], axes: &[Axis]) -> Result<()> {
        if &self.actual != group || kept != group.elements().elements() || axes != self.axes {
            return Err(Error::Invalid(
                "equivariant training action changed after initialization",
            ));
        }
        Ok(())
    }

    pub(crate) fn model(&self) -> Result<ActorCritic> {
        expand(&self.shape, &self.theta)
    }

    pub(crate) fn gradient(&self, gradient: &ActorCritic) -> Result<Vec<f64>> {
        pullback(&self.shape, gradient)
    }
}
