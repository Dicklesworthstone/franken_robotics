//! Paired action inference for a straight, obstacle-free Ackermann lane.
//! Raw inference stays on MlpHead::forward. Only the offline paired evaluator
//! constructs this adapter, with the same frozen layers for both views.

use crate::WeightsError;
use crate::linalg::Matrix;
use crate::xray::MlpHead;

use super::{ackermann_c2_group, eval_output_reynolds};

/// The adapter has a single supported observation and task stabilizer.
pub const CONTEXT: &str = "zoo-ackermann/straight-empty-lane/vehicle-state/1";
const CHANNELS: [&str; 5] = [
    "lateral_error_m",
    "speed_mps",
    "steer_rad",
    "throttle",
    "brake",
];
const SIGNS: [f64; 5] = [-1., 1., -1., 1., 1.];

/// One evaluation per view, including both orders of the Reynolds average.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActionPair {
    pub raw: [[f64; 3]; 2],
    pub projected: [[f64; 3]; 2],
}

impl ActionPair {
    /// Check the recorded commands against the two measured forward passes.
    /// Mirror parity alone would also accept a bypass that emits two zeros.
    pub fn is_projection(&self) -> bool {
        self.raw.iter().flatten().all(|v| v.is_finite())
            && (0..2).all(|view| {
                (0..3).all(|i| {
                    self.projected[view][i]
                        == self.raw[view][i].midpoint(SIGNS[i + 2] * self.raw[1 - view][i])
                })
            })
    }
}

/// Largest absolute C2 residual across steering, throttle and brake.
/// Use infinity for an invalid pair so a maximum over a suite cannot
/// silently discard a NaN (including infinity minus infinity).
pub fn mirror_defect(actions: &[[f64; 3]; 2]) -> f64 {
    if actions.iter().flatten().any(|v| !v.is_finite()) {
        return f64::INFINITY;
    }
    (0..3)
        .map(|i| (actions[0][i] - SIGNS[i + 2] * actions[1][i]).abs())
        .fold(0., f64::max)
}

#[derive(Debug)]
pub struct PairedHead<'a> {
    head: &'a MlpHead,
    output_action: Matrix,
}

impl<'a> PairedHead<'a> {
    /// Declarations are in tensor order. Missing declarations take precedence
    /// over inadmissible channels, including camera features and latent vectors.
    pub fn new(
        head: &'a MlpHead,
        context: &str,
        names: &[&str],
        signs: &[f64],
    ) -> Result<Self, WeightsError> {
        let unsupported =
            |reason, name: &str, observed: &str| WeightsError::SymmetrizationUnsupported {
                reason,
                pointer: format!("/symmetry/channels/{name}"),
                observed: observed.into(),
                required: format!("{CONTEXT} {CHANNELS:?} {SIGNS:?}"),
            };
        for (i, &name) in CHANNELS.iter().enumerate() {
            if names.get(i).is_none_or(|s| s.trim().is_empty()) || signs.get(i).is_none() {
                return Err(unsupported(
                    "undeclared-channel",
                    name,
                    "missing name or sign",
                ));
            }
        }
        if names.len() != CHANNELS.len() || signs.len() != SIGNS.len() || context != CONTEXT {
            return Err(unsupported("chiral-channel", "context", context));
        }
        for (i, &name) in CHANNELS.iter().enumerate() {
            if names[i] != name || signs[i] != SIGNS[i] {
                return Err(unsupported("chiral-channel", name, names[i]));
            }
        }
        let mut width = 2;
        for layer in &head.layers {
            let w = &layer.weight;
            if w.cols != width
                || w.rows == 0
                || w.rows != layer.bias.len()
                || w.rows.checked_mul(width) != Some(w.data.len())
            {
                return Err(WeightsError::ShapeMismatch {
                    context: format!("paired layer {}", layer.name),
                    expected: vec![layer.bias.len(), width],
                    observed: vec![w.rows, w.cols, w.data.len()],
                });
            }
            if w.data.iter().chain(&layer.bias).any(|v| !v.is_finite()) {
                return Err(WeightsError::NonFinite {
                    context: layer.name.clone(),
                });
            }
            width = w.rows;
        }
        if width != 3 {
            return Err(unsupported(
                "undeclared-channel",
                "output",
                "expected three controls",
            ));
        }
        let mut group = ackermann_c2_group(&signs[..2], &signs[2..]);
        Ok(Self {
            head,
            output_action: group.remove(1).rho_out,
        })
    }

    /// Input order is signed lateral error (m), forward speed (m/s).
    pub fn evaluate(&self, [error, speed]: [f64; 2]) -> Result<ActionPair, WeightsError> {
        if !error.is_finite() || !speed.is_finite() || speed < 0.0 {
            return Err(WeightsError::NonFinite {
                context: "paired vehicle state".into(),
            });
        }
        let action = |values: Vec<f64>| -> Result<[f64; 3], WeightsError> {
            values
                .try_into()
                .map_err(|v: Vec<_>| WeightsError::ShapeMismatch {
                    context: "paired action".into(),
                    expected: vec![3],
                    observed: vec![v.len()],
                })
        };
        let a = action(self.head.forward(&[error, speed])?)?;
        let b = action(self.head.forward(&[-error, speed])?)?;
        let project =
            |x: &[f64], y: &[f64]| action(eval_output_reynolds(x, y, &self.output_action)?);
        Ok(ActionPair {
            raw: [a, b],
            projected: [project(&a, &b)?, project(&b, &a)?],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xray::{Activation, DenseLayer};

    fn affine(bias: f64) -> MlpHead {
        MlpHead {
            layers: vec![DenseLayer {
                name: "action".into(),
                weight: Matrix::from_vec(3, 2, vec![1., 0., 0., 0., 0., 0.]).unwrap(),
                bias: vec![bias, 0.5, 0.1],
                activation: Activation::Linear,
            }],
        }
    }

    #[test]
    fn paired_action_removes_only_the_odd_bias_and_is_idempotent() {
        let head = affine(0.3);
        let paired = PairedHead::new(&head, CONTEXT, &CHANNELS, &SIGNS).unwrap();
        let pair = paired.evaluate([0.2, 1.]).unwrap();
        assert_eq!(head.forward(&[0.2, 1.]).unwrap(), [0.5, 0.5, 0.1]);
        assert!((mirror_defect(&pair.raw) - 0.6).abs() < 1e-14);
        assert!(mirror_defect(&pair.projected) < 1e-14);
        assert_eq!(pair.projected, [[0.2, 0.5, 0.1], [-0.2, 0.5, 0.1]]);
        assert!(pair.is_projection());
        for forged in [pair.raw, [[0.; 3]; 2]] {
            assert!(
                !ActionPair {
                    projected: forged,
                    ..pair
                }
                .is_projection()
            );
        }
        let [a, b] = pair.projected;
        assert_eq!(
            eval_output_reynolds(&a, &b, &paired.output_action).unwrap(),
            a
        );
        assert_eq!(paired.evaluate([-0.2, 1.]).unwrap().projected, [b, a]);
        let fixed = affine(0.);
        let unchanged = PairedHead::new(&fixed, CONTEXT, &CHANNELS, &SIGNS)
            .unwrap()
            .evaluate([0.2, 1.])
            .unwrap();
        assert_eq!(unchanged.raw, unchanged.projected);
        assert!(unchanged.is_projection());
    }

    #[test]
    fn paired_action_requires_complete_declared_vehicle_context() {
        let head = affine(0.3);
        let mut camera = CHANNELS;
        camera[0] = "camera";
        let missing = PairedHead::new(&head, CONTEXT, &camera, &SIGNS[..4]).unwrap_err();
        assert!(matches!(
            missing,
            WeightsError::SymmetrizationUnsupported {
                reason: "undeclared-channel",
                ..
            }
        ));
        assert!(PairedHead::new(&head, CONTEXT, &camera, &SIGNS).is_err());
        camera[0] = "latent";
        assert!(PairedHead::new(&head, CONTEXT, &camera, &SIGNS).is_err());
        assert!(PairedHead::new(&head, "one-sided payload", &CHANNELS, &SIGNS).is_err());
        for bad in [1., f64::NAN, f64::INFINITY, 0.] {
            let mut signs = SIGNS;
            signs[2] = bad;
            assert!(PairedHead::new(&head, CONTEXT, &CHANNELS, &signs).is_err());
        }
    }

    #[test]
    fn invalid_views_cannot_claim_zero_defect() {
        let valid = [[0.2, 0.5, 0.1], [-0.2, 0.5, 0.1]];
        assert_eq!(mirror_defect(&valid), 0.);
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for view in 0..2 {
                for channel in 0..3 {
                    let mut pair = valid;
                    pair[view][channel] = bad;
                    assert_eq!(mirror_defect(&pair), f64::INFINITY);
                    assert!(
                        !ActionPair {
                            raw: pair,
                            projected: valid
                        }
                        .is_projection()
                    );
                    assert!(
                        !ActionPair {
                            raw: valid,
                            projected: pair
                        }
                        .is_projection()
                    );
                }
            }
        }
        let mut head = affine(0.);
        head.layers[0].weight.data[0] = f64::MAX;
        let paired = PairedHead::new(&head, CONTEXT, &CHANNELS, &SIGNS).unwrap();
        for input in [[f64::NAN, 1.], [0., f64::INFINITY], [0., -1.], [2., 1.]] {
            assert!(paired.evaluate(input).is_err());
        }
    }
}
