//! Five typed Algebraic Weight-Space Programming surgical operators, Cosmetic-Twin
//! Trigger Invariance Filter (`FROB-REF-508`), `KILL-WSP-BRICK` guard (`FROB-REF-510`),
//! four exact zero-data `AnalyticalWeightCompile` physics micro-modules, patch composition
//! (`FROB-REF-506`), and `O(log N)` patch bisection (`UWSP-01`, `UWSP-03`).

use std::collections::{BTreeMap, BTreeSet};

use frob_core::id::{Blake3, hash_blob};
use frob_core::json::{Limits, admit};

use crate::domain_hash_hex;
use crate::linalg::{Matrix, spectral_norm_2};
use crate::project::{AnchorBank, DualWoodburyProjector, SymmetryMode, apply_symmetry_projection};
use crate::safetensors::{SafeTensorsArchive, TensorData};
use crate::ulp::{UlpFidelityReport, check_ulp_fidelity};
use crate::xray::{Activation, DenseLayer, DormancyReceipt, MlpHead};
use crate::{PatchId, TensorDtype, WeightId, WeightsError};

/// Four built-in exact zero-data analytical physics micro-modules compiled directly
/// into deterministic ReLU/MLP weight matrices (`UWSP-03`).
#[derive(Debug, Clone, PartialEq)]
pub enum AnalyticalModuleKind {
    /// Exact 2-ReLU linear torque derating from `tau_max` at `t_warn` to `0.0` at `t_max`.
    TorqueThermalBarrier {
        t_warn: f64,
        t_max: f64,
        tau_max: f64,
    },
    /// Exact 4-ReLU steering-angle saturation `[-delta_max, +delta_max]` and rate clamp (`KA-266`).
    AckermannSteerRate {
        wheelbase_m: f64,
        delta_max_rad: f64,
        rate_max_rad_s: f64,
        dt_s: f64,
    },
    /// Conservative 16-gon inner polytope friction-circle clamp (`sqrt(ax^2 + ay^2) <= mu * g`).
    FrictionCircle {
        mu: f64,
        gravity_mps2: f64,
        facets: usize,
    },
    /// Certified piecewise-linear stopping-distance brake demand barrier `v^2 / (2 * d_clear)`.
    StoppingDistance {
        a_max_mps2: f64,
        d_min_m: f64,
        v_knots: Vec<f64>,
    },
}

/// Compiled pure-Rust ReLU residual micro-module (zero training data, zero gradient steps).
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledPhysicsModule {
    pub name: String,
    pub head: MlpHead,
    pub max_pwl_error_bound: f64,
}

impl AnalyticalModuleKind {
    /// Compile the closed-form physics law directly into deterministic MLP weights.
    pub fn compile(&self) -> Result<CompiledPhysicsModule, WeightsError> {
        match self {
            Self::TorqueThermalBarrier {
                t_warn,
                t_max,
                tau_max,
            } => {
                if !(t_warn.is_finite()
                    && t_max.is_finite()
                    && tau_max.is_finite()
                    && *t_max > *t_warn
                    && *tau_max > 0.0)
                {
                    return Err(WeightsError::NonFinite {
                        context: "TorqueThermalBarrier invalid bounds".to_owned(),
                    });
                }
                let slope = *tau_max / (*t_max - *t_warn);
                if !slope.is_finite() {
                    return Err(WeightsError::NonFinite {
                        context: "TorqueThermalBarrier slope overflow".to_owned(),
                    });
                }
                // Input: [T] -> h1 = ReLU(T - t_warn), h2 = ReLU(T - t_max)
                // Output: tau_max - slope * h1 + slope * h2 (exact zero error everywhere!)
                let l1 = DenseLayer {
                    name: "thermal_hidden".to_owned(),
                    weight: Matrix::from_vec(2, 1, vec![1.0, 1.0])?,
                    bias: vec![-*t_warn, -*t_max],
                    activation: Activation::Relu,
                };
                let l2 = DenseLayer {
                    name: "thermal_out".to_owned(),
                    weight: Matrix::from_vec(1, 2, vec![-slope, slope])?,
                    bias: vec![*tau_max],
                    activation: Activation::Linear,
                };
                Ok(CompiledPhysicsModule {
                    name: "torque-thermal-barrier".to_owned(),
                    head: MlpHead {
                        layers: vec![l1, l2],
                    },
                    max_pwl_error_bound: 0.0,
                })
            }
            Self::AckermannSteerRate {
                wheelbase_m,
                delta_max_rad,
                rate_max_rad_s,
                dt_s,
            } => {
                if !(wheelbase_m.is_finite()
                    && delta_max_rad.is_finite()
                    && rate_max_rad_s.is_finite()
                    && dt_s.is_finite()
                    && *wheelbase_m > 0.0
                    && *delta_max_rad > 0.0
                    && *rate_max_rad_s > 0.0
                    && *dt_s > 0.0)
                {
                    return Err(WeightsError::NonFinite {
                        context: "AckermannSteerRate invalid params".to_owned(),
                    });
                }
                let step_lim = *rate_max_rad_s * *dt_s;
                if !step_lim.is_finite() {
                    return Err(WeightsError::NonFinite {
                        context: "AckermannSteerRate step limit overflow".to_owned(),
                    });
                }
                // Input: [delta_cmd, delta_prev].
                // Layer 1 (4 ReLU + 2 passthrough identities):
                //   h0 = ReLU((cmd - prev) - step_lim)
                //   h1 = ReLU((prev - cmd) - step_lim)
                //   h2 = ReLU(cmd)          (used with h3 to reconstruct cmd exactly)
                //   h3 = ReLU(-cmd)
                // Output after rate clamp: r = cmd - h0 + h1.
                // Layer 2 (2 ReLU + 2 passthrough) saturates r onto [-delta_max, +delta_max]:
                //   s0 = ReLU(r - delta_max), s1 = ReLU(-r - delta_max), s2 = ReLU(r), s3 = ReLU(-r)
                // Output: s2 - s3 - s0 + s1 = clamp(r, -delta_max, +delta_max) EXACT!
                let l1 = DenseLayer {
                    name: "ackermann_rate_hidden".to_owned(),
                    weight: Matrix::from_vec(
                        4,
                        2,
                        vec![
                            1.0, -1.0, // cmd - prev
                            -1.0, 1.0, // prev - cmd
                            1.0, 0.0, // +cmd
                            -1.0, 0.0, // -cmd
                        ],
                    )?,
                    bias: vec![-step_lim, -step_lim, 0.0, 0.0],
                    activation: Activation::Relu,
                };
                // Reconstruct rate-clamped r = h2 - h3 - h0 + h1, feed into angle-saturation ReLUs.
                let l2 = DenseLayer {
                    name: "ackermann_sat_hidden".to_owned(),
                    weight: Matrix::from_vec(
                        4,
                        4,
                        vec![
                            -1.0, 1.0, 1.0, -1.0, // +r
                            1.0, -1.0, -1.0, 1.0, // -r
                            -1.0, 1.0, 1.0, -1.0, // +r (pass)
                            1.0, -1.0, -1.0, 1.0, // -r (pass)
                        ],
                    )?,
                    bias: vec![-*delta_max_rad, -*delta_max_rad, 0.0, 0.0],
                    activation: Activation::Relu,
                };
                let l3 = DenseLayer {
                    name: "ackermann_out".to_owned(),
                    weight: Matrix::from_vec(1, 4, vec![-1.0, 1.0, 1.0, -1.0])?,
                    bias: vec![0.0],
                    activation: Activation::Linear,
                };
                Ok(CompiledPhysicsModule {
                    name: "ackermann-steer-rate".to_owned(),
                    head: MlpHead {
                        layers: vec![l1, l2, l3],
                    },
                    max_pwl_error_bound: 0.0,
                })
            }
            Self::FrictionCircle {
                mu,
                gravity_mps2,
                facets,
            } => {
                const MAX_FRICTION_CIRCLE_FACETS: usize = 4096;
                if *facets > MAX_FRICTION_CIRCLE_FACETS {
                    return Err(WeightsError::ShapeMismatch {
                        context: "FrictionCircle facets exceeds compile cap".to_owned(),
                        expected: vec![MAX_FRICTION_CIRCLE_FACETS],
                        observed: vec![*facets],
                    });
                }
                let n = (*facets).max(8);
                if !(mu.is_finite() && gravity_mps2.is_finite() && *mu > 0.0 && *gravity_mps2 > 0.0)
                {
                    return Err(WeightsError::NonFinite {
                        context: "FrictionCircle requires finite mu > 0 and g > 0".to_owned(),
                    });
                }
                let radius = *mu * *gravity_mps2;
                if !radius.is_finite() || radius <= 0.0 {
                    return Err(WeightsError::NonFinite {
                        context: "FrictionCircle requires finite mu * g > 0".to_owned(),
                    });
                }
                // Exact Euclidean projection Pi_K onto the inscribed regular N-gon
                // K = { a : n_k . a <= h, k = 0..N-1 } with h = mu * g * cos(pi / N)
                // (vertices lie on the friction circle at radius mu * g; UWSP-03):
                //
                //   Pi_K(a) = a - sum_k lambda_k * n_k
                //   lambda_k = ReLU(min(s_k, (s_k - c*s_{k+1})/(1-c^2), (s_k - c*s_{k-1})/(1-c^2)))
                //   s_k = n_k . a - h,  c = cos(2*pi / N), indices mod N.
                //
                // Using min(x, y, z) = x - ReLU(x - y + ReLU(y - z)), this compiles exactly
                // into 3 ReLU hidden layers of width (N + 4) plus a 2-output linear layer
                // (for N = 16: 60 + 420 + 420 + 42 = 942 parameters, exact up to rounding).
                let half_angle = std::f64::consts::PI / (n as f64);
                let h = radius * half_angle.cos();
                let step = 2.0 * std::f64::consts::PI / (n as f64);
                let c = step.cos();
                let denom = 1.0 - c * c;
                if !(h.is_finite() && denom > 0.0 && (c / denom).is_finite()) {
                    return Err(WeightsError::NonFinite {
                        context: "FrictionCircle polytope geometry overflow".to_owned(),
                    });
                }
                let normals: Vec<(f64, f64)> = (0..n)
                    .map(|k| {
                        let theta = (k as f64) * step;
                        (theta.cos(), theta.sin())
                    })
                    .collect();
                let width = n + 4;

                // Layer 1 (width x 2, ReLU):
                //   u1[k] = ReLU(y_k - z_k) = ReLU((c / (1 - c^2)) * (n_{k-1} - n_{k+1}) . a)
                //   p[0..4] = [ReLU(+ax), ReLU(-ax), ReLU(+ay), ReLU(-ay)]
                let mut w1 = Vec::with_capacity(width * 2);
                let b1 = vec![0.0_f64; width];
                for k in 0..n {
                    let (nx_prev, ny_prev) = normals[(k + n - 1) % n];
                    let (nx_next, ny_next) = normals[(k + 1) % n];
                    w1.push((c / denom) * (nx_prev - nx_next));
                    w1.push((c / denom) * (ny_prev - ny_next));
                }
                w1.extend_from_slice(&[1.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, -1.0]);

                // Layer 2 (width x width, ReLU):
                //   u2[k] = ReLU((c / (1 - c^2)) * (n_{k+1} - c*n_k) . a - (c / (1 + c))*h + u1[k])
                //   p[0..4] pass-through
                let mut w2 = vec![0.0_f64; width * width];
                let mut b2 = vec![0.0_f64; width];
                let b2_val = -(c / (1.0 + c)) * h;
                for k in 0..n {
                    let (nx, ny) = normals[k];
                    let (nx_next, ny_next) = normals[(k + 1) % n];
                    let vx = (c / denom) * (nx_next - c * nx);
                    let vy = (c / denom) * (ny_next - c * ny);
                    let row = k * width;
                    w2[row + k] = 1.0;
                    w2[row + n] = vx;
                    w2[row + n + 1] = -vx;
                    w2[row + n + 2] = vy;
                    w2[row + n + 3] = -vy;
                    b2[k] = b2_val;
                }
                for j in 0..4 {
                    w2[(n + j) * width + (n + j)] = 1.0;
                }

                // Layer 3 (width x width, ReLU):
                //   lambda[k] = ReLU(n_k . a - h - u2[k])
                //   p[0..4] pass-through
                let mut w3 = vec![0.0_f64; width * width];
                let mut b3 = vec![0.0_f64; width];
                for k in 0..n {
                    let (nx, ny) = normals[k];
                    let row = k * width;
                    w3[row + k] = -1.0;
                    w3[row + n] = nx;
                    w3[row + n + 1] = -nx;
                    w3[row + n + 2] = ny;
                    w3[row + n + 3] = -ny;
                    b3[k] = -h;
                }
                for j in 0..4 {
                    w3[(n + j) * width + (n + j)] = 1.0;
                }

                // Layer 4 (2 x width, Linear): a - sum_k lambda[k] * n_k
                let mut w4 = vec![0.0_f64; 2 * width];
                for k in 0..n {
                    let (nx, ny) = normals[k];
                    w4[k] = -nx;
                    w4[width + k] = -ny;
                }
                w4[n] = 1.0;
                w4[n + 1] = -1.0;
                w4[width + n + 2] = 1.0;
                w4[width + n + 3] = -1.0;

                let l1 = DenseLayer {
                    name: "friction_diff".to_owned(),
                    weight: Matrix::from_vec(width, 2, w1)?,
                    bias: b1,
                    activation: Activation::Relu,
                };
                let l2 = DenseLayer {
                    name: "friction_min_inner".to_owned(),
                    weight: Matrix::from_vec(width, width, w2)?,
                    bias: b2,
                    activation: Activation::Relu,
                };
                let l3 = DenseLayer {
                    name: "friction_lambda".to_owned(),
                    weight: Matrix::from_vec(width, width, w3)?,
                    bias: b3,
                    activation: Activation::Relu,
                };
                let l4 = DenseLayer {
                    name: "friction_project".to_owned(),
                    weight: Matrix::from_vec(2, width, w4)?,
                    bias: vec![0.0, 0.0],
                    activation: Activation::Linear,
                };
                Ok(CompiledPhysicsModule {
                    name: "friction-circle".to_owned(),
                    head: MlpHead {
                        layers: vec![l1, l2, l3, l4],
                    },
                    max_pwl_error_bound: radius - h,
                })
            }
            Self::StoppingDistance {
                a_max_mps2,
                d_min_m,
                v_knots,
            } => {
                if !(a_max_mps2.is_finite()
                    && d_min_m.is_finite()
                    && *a_max_mps2 > 0.0
                    && *d_min_m > 0.0
                    && v_knots.len() >= 2
                    && v_knots.iter().all(|v| v.is_finite() && *v >= 0.0))
                {
                    return Err(WeightsError::NonFinite {
                        context:
                            "StoppingDistance requires finite a_max>0, d_min>0, >=2 non-negative finite knots"
                                .to_owned(),
                    });
                }
                // Compile exact piecewise-linear secant approximation of f(v) = v^2 / (2 * d_min)
                // clamped at a_max over sorted, strictly increasing non-negative knots v_0 < ... < v_K.
                // Input: [v_mps].
                let mut knots = v_knots.clone();
                knots.sort_by(f64::total_cmp);
                if knots.windows(2).any(|w| w[1] <= w[0]) {
                    return Err(WeightsError::NonFinite {
                        context: "StoppingDistance requires strictly distinct speed knots"
                            .to_owned(),
                    });
                }
                let mut slopes = Vec::with_capacity(knots.len() - 1);
                let mut max_err = 0.0_f64;
                for i in 0..(knots.len() - 1) {
                    let v0 = knots[i];
                    let v1 = knots[i + 1];
                    let dv = v1 - v0;
                    let f0 = (v0 * v0) / (2.0 * *d_min_m);
                    let f1 = (v1 * v1) / (2.0 * *d_min_m);
                    let slope = (f1 - f0) / dv;
                    if !slope.is_finite() {
                        return Err(WeightsError::NonFinite {
                            context: "StoppingDistance secant slope overflow".to_owned(),
                        });
                    }
                    slopes.push(slope);
                    // Exact max quadratic secant error for f(v) = v^2 / (2 * d_min) on [v0, v1]:
                    // f''(v) = 1 / d_min => sup |L(v) - f(v)| = f'' * dv^2 / 8 = dv^2 / (8 * d_min).
                    let seg_err = (dv * dv) / (8.0 * *d_min_m);
                    if !seg_err.is_finite() {
                        return Err(WeightsError::NonFinite {
                            context: "StoppingDistance error bound overflow".to_owned(),
                        });
                    }
                    if seg_err > max_err {
                        max_err = seg_err;
                    }
                }
                let mut w1 = Vec::with_capacity(knots.len() - 1);
                let mut b1 = Vec::with_capacity(knots.len() - 1);
                let mut w2 = Vec::with_capacity(knots.len() - 1);
                let mut prev_slope = 0.0;
                for (i, &s) in slopes.iter().enumerate() {
                    w1.push(1.0);
                    b1.push(-knots[i]);
                    w2.push(s - prev_slope);
                    prev_slope = s;
                }
                let f_init = (knots[0] * knots[0]) / (2.0 * *d_min_m);
                let f_init_shifted = f_init - *a_max_mps2;
                if !(f_init.is_finite() && f_init_shifted.is_finite()) {
                    return Err(WeightsError::NonFinite {
                        context: "StoppingDistance initial bias overflow".to_owned(),
                    });
                }
                let l1 = DenseLayer {
                    name: "stop_pwl_knots".to_owned(),
                    weight: Matrix::from_vec(knots.len() - 1, 1, w1)?,
                    bias: b1,
                    activation: Activation::Relu,
                };
                // Layer 2 computes raw demand a_raw = ReLU(pwl) and excess above a_max:
                //   u0 = ReLU(pwl), u1 = ReLU(pwl - a_max) -> out = u0 - u1 = clamp(pwl, 0, a_max).
                let mut w2_mat = Vec::with_capacity(2 * w2.len());
                w2_mat.extend_from_slice(&w2);
                w2_mat.extend_from_slice(&w2);
                let l2 = DenseLayer {
                    name: "stop_clamp_hidden".to_owned(),
                    weight: Matrix::from_vec(2, w2.len(), w2_mat)?,
                    bias: vec![f_init, f_init_shifted],
                    activation: Activation::Relu,
                };
                let l3 = DenseLayer {
                    name: "stop_out".to_owned(),
                    weight: Matrix::from_vec(1, 2, vec![1.0, -1.0])?,
                    bias: vec![0.0],
                    activation: Activation::Linear,
                };
                Ok(CompiledPhysicsModule {
                    name: "stopping-distance".to_owned(),
                    head: MlpHead {
                        layers: vec![l1, l2, l3],
                    },
                    max_pwl_error_bound: max_err,
                })
            }
        }
    }
}

/// Evaluate the exact conservative friction-circle clamp for arbitrary `(ax, ay)` via
/// radial normalization when outside the compiled inner polytope (guaranteed `<= mu * g`).
#[must_use]
pub fn apply_friction_circle_barrier(ax: f64, ay: f64, mu: f64, gravity_mps2: f64) -> (f64, f64) {
    if !(ax.is_finite() && ay.is_finite() && mu.is_finite() && gravity_mps2.is_finite()) {
        return (0.0, 0.0);
    }
    let lim = mu * gravity_mps2;
    if !lim.is_finite() || lim <= 0.0 {
        return (0.0, 0.0);
    }
    let norm = ax.hypot(ay);
    if !norm.is_finite() {
        return (0.0, 0.0);
    }
    if norm <= lim || norm == 0.0 {
        (ax, ay)
    } else {
        // Scale via unit direction `(ax / norm, ay / norm)` to avoid intermediate overflow.
        ((ax / norm) * lim, (ay / norm) * lim)
    }
}

/// Cosmetic-twin invariance check for a linear trigger `v^T z - tau > 0` (`FROB-REF-508`).
///
/// Requires `v^T z - tau > min_margin` on 100% of `cosmetic_failure_twins` AND
/// `v^T z - tau <= 0.0` on 100% of `physical_safe_twins`.
pub fn check_cosmetic_twin_invariance(
    trigger_weight: &[f64],
    threshold_tau: f64,
    cosmetic_failure_twins: &[Vec<f64>],
    physical_safe_twins: &[Vec<f64>],
    min_margin: f64,
) -> Result<(f64, f64), WeightsError> {
    if cosmetic_failure_twins.is_empty() {
        return Err(WeightsError::TriggerCosmeticOverfit {
            detail: "cosmetic_failure_twins cannot be empty".to_owned(),
        });
    }
    if !threshold_tau.is_finite()
        || !min_margin.is_finite()
        || trigger_weight.iter().any(|x| !x.is_finite())
    {
        return Err(WeightsError::NonFinite {
            context: "cosmetic_twin_invariance".to_owned(),
        });
    }
    let dot = |z: &[f64]| -> Result<f64, WeightsError> {
        if z.len() != trigger_weight.len() {
            return Err(WeightsError::ShapeMismatch {
                context: "cosmetic_twin_invariance".to_owned(),
                expected: vec![trigger_weight.len()],
                observed: vec![z.len()],
            });
        }
        if z.iter().any(|x| !x.is_finite()) {
            return Err(WeightsError::NonFinite {
                context: "cosmetic_twin_invariance twin vector".to_owned(),
            });
        }
        let acc: f64 = trigger_weight
            .iter()
            .zip(z.iter())
            .map(|(a, b)| a * b)
            .sum();
        if !acc.is_finite() {
            return Err(WeightsError::NonFinite {
                context: "cosmetic_twin_invariance dot product".to_owned(),
            });
        }
        Ok(acc)
    };

    let mut min_fail_margin = f64::INFINITY;
    for (idx, z) in cosmetic_failure_twins.iter().enumerate() {
        let margin = dot(z)? - threshold_tau;
        if !margin.is_finite() {
            return Err(WeightsError::NonFinite {
                context: format!("cosmetic failure twin #{idx} margin"),
            });
        }
        if margin < min_fail_margin {
            min_fail_margin = margin;
        }
        if margin <= min_margin {
            return Err(WeightsError::TriggerCosmeticOverfit {
                detail: format!(
                    "cosmetic failure twin #{idx} margin {margin:.6} <= required {min_margin:.6}"
                ),
            });
        }
    }

    let mut max_safe_act = f64::NEG_INFINITY;
    for (idx, z) in physical_safe_twins.iter().enumerate() {
        let act = dot(z)? - threshold_tau;
        if !act.is_finite() {
            return Err(WeightsError::NonFinite {
                context: format!("physical-safe twin #{idx} activation"),
            });
        }
        if act > max_safe_act {
            max_safe_act = act;
        }
        if act > 0.0 {
            return Err(WeightsError::TriggerCosmeticOverfit {
                detail: format!(
                    "physical-safe twin #{idx} false-triggered with activation {act:.6} > 0"
                ),
            });
        }
    }
    Ok((min_fail_margin, max_safe_act))
}

/// Target scope of a surgical weight edit (used by `KILL-WSP-BRICK` enforcement `FROB-REF-510`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditTargetScope {
    Backbone,
    ActionHead,
    ResidualSubHead,
}

/// Five typed Algebraic Weight-Space Programming surgical operators (`UWSP-03`).
#[derive(Debug, Clone, PartialEq)]
pub enum SurgicalOperator {
    /// Reprogram verified multi-regime dormant neurons (requires `DormancyReceipt`, `FROB-REF-507`).
    DormantNeuronInject {
        tensor_in: String,
        tensor_out: String,
        neuron_indices: Vec<usize>,
        trigger_weights: Vec<Vec<f64>>,
        trigger_biases: Vec<f64>,
        action_deltas: Vec<Vec<f64>>,
    },
    /// Zero-destruction `f32` gated residual bank appended beside frozen weights (always safe under `bf16` & `KILL-WSP-BRICK`).
    SafeResidualSlot {
        slot_name: String,
        trigger_weights: Matrix,
        trigger_biases: Vec<f64>,
        action_deltas: Matrix,
    },
    /// Low-rank matrix update `Delta W = sum_i sigma_i u_i v_i^T` projected via Tikhonov `P_lambda` + Dual Symmetry.
    RankKCausalEdit {
        tensor: String,
        u: Matrix,
        sigma: Vec<f64>,
        v: Matrix,
    },
    /// Scale/re-bias specific neurons to damp oscillation/loops (MIT Qwen 0.016% loop fix / Nexar steering).
    NeuronSteerClamp {
        tensor: String,
        neuron_indices: Vec<usize>,
        scale_factors: Vec<f64>,
    },
    /// Compile an exact closed-form physics barrier directly into residual MLP weights (zero training data).
    AnalyticalWeightCompile {
        slot_name: String,
        module: AnalyticalModuleKind,
    },
}

type TensorDeltas = BTreeMap<String, (Vec<usize>, TensorDtype, Vec<f64>)>;
/// Per tensor: its shape, dtype and the borrowed deltas each stacked edit contributes, keyed by edit index.
type TensorEntryRefs<'a> = BTreeMap<String, (Vec<usize>, TensorDtype, Vec<(usize, &'a [f64])>)>;

/// Maximum ordered lineage in a measured edit file (UWSP-01).
pub const MAX_PATCH_MEMBERS: usize = 1024;

/// Content-addressed `.fwpatch` delta object (`frob.weightpatch/1`).
#[derive(Debug, Clone, PartialEq)]
pub struct WeightPatch {
    pub patch_id: PatchId,
    pub parent_weight_id: WeightId,
    pub patched_weight_id: WeightId,
    pub operator_kind: String,
    pub target_scope: EditTargetScope,
    /// Dense additive deltas per tensor name (`f64` canonical deltas), or newly appended `f32` slot tensors.
    pub tensor_deltas: TensorDeltas,
    /// Newly appended residual slot tensors (for `SafeResidualSlot` and `AnalyticalWeightCompile`).
    pub appended_tensors: BTreeMap<String, TensorData>,
    pub params_modified: u64,
    pub params_total: u64,
    pub frobenius_norm_delta: f64,
    pub ulp_reports: Vec<UlpFidelityReport>,
    /// Identity of the ordered bank actually checked, absent for unmeasured edits.
    pub anchor_bank_digest: Option<Blake3>,
    // Retain the bound through nested composition. Never infer an allowed
    // deviation from the (usually much smaller) measured maximum.
    anchor_limit: Option<f64>,
    constituents: Option<Vec<PatchId>>,
    /// Larger of the requested and stored effects on that bank.
    pub max_anchor_leakage: f64,
    pub symmetry_defect: f64,
}

fn edit_id(
    parent: &WeightId,
    patched: &WeightId,
    kind: &str,
    modified: u64,
    bank: Option<Blake3>,
) -> Result<PatchId, WeightsError> {
    let edit = format!("{parent}:{patched}:{kind}:{modified}");
    // Keep the original identity for edits that did not measure a bank.
    let hash = match bank {
        None => domain_hash_hex("frob.weightpatch/1", edit.as_bytes()),
        Some(id) => domain_hash_hex(
            "frob.weightpatch.anchored/1",
            format!("{edit}:{}", id.to_hex()).as_bytes(),
        ),
    };
    PatchId::from_hex_str(&hash)
}

fn composition_id(
    parent: &WeightId,
    patched: &WeightId,
    members: &[PatchId],
    bank: Option<Blake3>,
) -> Result<PatchId, WeightsError> {
    let mut preimage = format!("{parent}:{patched}:{}", members.len());
    let domain = if let Some(id) = bank {
        preimage.push(':');
        preimage.push_str(&id.to_hex());
        for member in members {
            preimage.push(':');
            preimage.push_str(member.as_str());
        }
        "frob.weightpatch.compose.anchored/1"
    } else {
        // Preserve historical unmeasured composition IDs.
        "frob.weightpatch.compose/1"
    };
    PatchId::from_hex_str(&domain_hash_hex(domain, preimage.as_bytes()))
}

/// Measure the actual change to a linear action head plus newly appended
/// residual slots. Reject any other change rather than omit it from the norm.
pub fn checkpoint_anchor_leakage(
    parent: &SafeTensorsArchive,
    patched: &SafeTensorsArchive,
    head: &str,
    bank: &AnchorBank,
) -> Result<f64, WeightsError> {
    if bank.samples().is_empty() || bank.dim == 0 || head.starts_with("residual_slot.") {
        return Err(WeightsError::ShapeMismatch {
            context: "expected nonempty anchors and a linear action head".to_owned(),
            expected: vec![1, 1],
            observed: vec![bank.samples().len(), bank.dim],
        });
    }
    for (name, tensor) in &parent.tensors {
        if name != head && patched.tensors.get(name) != Some(tensor) {
            return Err(WeightsError::DigestMismatch {
                context: format!("unaccounted checkpoint change to `{name}`"),
                expected: "unchanged outside action head".to_owned(),
                observed: "modified or missing".to_owned(),
            });
        }
    }
    let appended = patched
        .tensors
        .iter()
        .filter(|(name, _)| !parent.tensors.contains_key(*name))
        .map(|(name, tensor)| (name.as_str(), tensor))
        .collect();
    joint_leakage(parent, patched, bank, f64::MAX, Some(head), None, &appended)
}

// Measure the joint action per row, since different slots can reinforce
// or cancel each other. Decode the f32 slots once, outside the row loop.
fn joint_leakage(
    parent: &SafeTensorsArchive,
    composed: &SafeTensorsArchive,
    bank: &AnchorBank,
    limit: f64,
    head: Option<&str>,
    requested_delta: Option<&[f64]>,
    appended: &BTreeMap<&str, &TensorData>,
) -> Result<f64, WeightsError> {
    let mut slots = Vec::new();
    for (key, weights) in appended {
        let Some(slot) = key.strip_suffix(".trigger_weight") else {
            continue;
        };
        let field = |suffix: &str| {
            appended
                .get(format!("{slot}.{suffix}").as_str())
                .copied()
                .ok_or_else(|| WeightsError::DigestMismatch {
                    context: slot.to_owned(),
                    expected: suffix.to_owned(),
                    observed: "missing".to_owned(),
                })
        };
        let bias = field("trigger_bias")?;
        let actions = field("action_delta")?;
        let width = bias.numel();
        let outputs = actions.shape.first().copied().unwrap_or(0);
        if !slot.starts_with("residual_slot.")
            || slot == "residual_slot."
            || [weights.dtype, bias.dtype, actions.dtype] != [TensorDtype::F32; 3]
            || width == 0
            || outputs == 0
            || bias.shape != [width]
            || weights.shape != [width, bank.dim]
            || actions.shape != [outputs, width]
        {
            return Err(WeightsError::ShapeMismatch {
                context: format!("expected a complete f32 SafeResidualSlot `{slot}`"),
                expected: vec![width, bank.dim],
                observed: weights.shape.clone(),
            });
        }
        let biases = bias.to_f64_vec()?;
        let triggers = Matrix::from_vec(biases.len(), bank.dim, weights.to_f64_vec()?)?;
        let outputs = Matrix::from_vec(outputs, width, actions.to_f64_vec()?)?;
        slots.push((slot, triggers, biases, outputs));
    }
    if slots.len() * 3 != appended.len() {
        return Err(WeightsError::ShapeMismatch {
            context: "protected residual slot fields".to_owned(),
            expected: vec![slots.len() * 3],
            observed: vec![appended.len()],
        });
    }
    let measure = |linear: Option<&Matrix>| {
        bank.check_leakage(limit, |z| {
            let mut total = linear.map(|m| m.mul_vec(z)).transpose()?;
            for (name, weights, biases, actions) in &slots {
                let effect = residual_effect(name, weights, biases, actions, z)?;
                let sum = total.get_or_insert_with(|| vec![0.0; effect.len()]);
                if sum.len() != effect.len() {
                    return Err(WeightsError::ShapeMismatch {
                        context: format!("residual action width for {name}"),
                        expected: vec![sum.len()],
                        observed: vec![effect.len()],
                    });
                }
                for (x, change) in sum.iter_mut().zip(effect) {
                    *x += change;
                }
            }
            Ok(total.unwrap_or_default())
        })
    };
    let Some(name) = head else {
        return measure(None);
    };
    let (Some(before), Some(after)) = (parent.tensors.get(name), composed.tensors.get(name)) else {
        return Err(WeightsError::DigestMismatch {
            context: "protected action head".to_owned(),
            expected: name.to_owned(),
            observed: "missing".to_owned(),
        });
    };
    if before.dtype != after.dtype
        || before.shape != after.shape
        || !matches!(before.shape.as_slice(), [rows, cols] if *rows > 0 && *cols == bank.dim)
    {
        return Err(WeightsError::ShapeMismatch {
            context: format!(
                "protected head `{name}` requires matching dtype, shape and bank width"
            ),
            expected: before.shape.clone(),
            observed: after.shape.clone(),
        });
    }
    let mut effective = after.to_f64_vec()?;
    for (x, b) in effective.iter_mut().zip(before.to_f64_vec()?) {
        *x -= b;
    }
    let mut linear = Matrix::from_vec(before.shape[0], bank.dim, effective)?;
    let stored = measure(Some(&linear))?;
    if let Some(delta) = requested_delta
        && delta != linear.data.as_slice()
    {
        linear.data.copy_from_slice(delta);
        return Ok(stored.max(measure(Some(&linear))?));
    }
    Ok(stored)
}

fn invalid_patch(detail: &str) -> WeightsError {
    WeightsError::DigestMismatch {
        context: "frob.weightpatch/1".to_owned(),
        expected: "canonical measured edit for this parent and bank".to_owned(),
        observed: detail.to_owned(),
    }
}

impl WeightPatch {
    fn combined_leakage(
        &self,
        parent: &SafeTensorsArchive,
        composed: &SafeTensorsArchive,
        bank: &AnchorBank,
        limit: f64,
    ) -> Result<f64, WeightsError> {
        if self.tensor_deltas.len() > 1 {
            return Err(WeightsError::ShapeMismatch {
                context: "protected composition requires a common action head".to_owned(),
                expected: vec![1],
                observed: vec![self.tensor_deltas.len()],
            });
        }
        let (name, delta) = self
            .tensor_deltas
            .first_key_value()
            .map(|(name, (_, _, delta))| (name.as_str(), delta.as_slice()))
            .unzip();
        let appended = self
            .appended_tensors
            .iter()
            .map(|(key, tensor)| (key.as_str(), tensor))
            .collect();
        joint_leakage(parent, composed, bank, limit, name, delta, &appended)
    }

    /// Check both the samples and their binding to this particular patch.
    pub fn verify_anchor_bank(&self, bank: &AnchorBank) -> Result<(), WeightsError> {
        let observed = bank.sample_digest();
        if self.anchor_bank_digest != Some(observed) {
            return Err(WeightsError::DigestMismatch {
                context: "protected samples".to_owned(),
                expected: self
                    .anchor_bank_digest
                    .map_or_else(|| "unbound".to_owned(), |id| id.to_hex()),
                observed: observed.to_hex(),
            });
        }
        self.verify_edit_id()
    }

    fn verify_edit_id(&self) -> Result<(), WeightsError> {
        let observed = match &self.constituents {
            Some(ids) if self.operator_kind == "Composed" => composition_id(
                &self.parent_weight_id,
                &self.patched_weight_id,
                ids,
                self.anchor_bank_digest,
            )?,
            _ => edit_id(
                &self.parent_weight_id,
                &self.patched_weight_id,
                &self.operator_kind,
                self.params_modified,
                self.anchor_bank_digest,
            )?,
        };
        if self.patch_id != observed {
            return Err(WeightsError::DigestMismatch {
                context: "weight patch anchor binding".to_owned(),
                expected: self.patch_id.to_string(),
                observed: observed.to_string(),
            });
        }
        Ok(())
    }

    #[must_use]
    pub fn modified_fraction(&self) -> f64 {
        if self.params_total == 0 {
            0.0
        } else {
            (self.params_modified as f64) / (self.params_total as f64)
        }
    }

    /// Reopen a measured edit using the full-file BLAKE3 returned by the
    /// writer. The tensor digest alone does not cover the original limit.
    /// Replay the final deltas without projecting them a second time.
    pub fn read_measured(
        bytes: &[u8],
        expected_blake3: &str,
        parent: &SafeTensorsArchive,
        bank: &AnchorBank,
    ) -> Result<Self, WeightsError> {
        let observed = hash_blob(bytes).to_hex();
        if observed != expected_blake3 {
            return Err(WeightsError::DigestMismatch {
                context: "patch_blake3".into(),
                expected: expected_blake3.to_owned(),
                observed,
            });
        }
        let archive = SafeTensorsArchive::decode_and_verify(bytes)?;
        let header = archive
            .metadata
            .get("frob.weightpatch/1")
            .ok_or_else(|| invalid_patch("missing patch metadata"))?;
        let admitted = admit(header.as_bytes(), &Limits::default())
            .map_err(|_| invalid_patch("invalid patch metadata"))?;
        let meta = admitted.value();
        let field = |key: &str| {
            meta.get(key)
                .and_then(|v| v.as_str())
                .ok_or_else(|| invalid_patch(key))
        };
        let number = |key: &str| {
            meta.get(key)
                .and_then(|v| v.as_f64_lexeme().ok())
                .map(|(_, value)| value)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .ok_or_else(|| invalid_patch(key))
        };
        let parent_id = parent.compute_weight_id();
        if field("parent_weight_id")? != parent_id.as_str() {
            return Err(invalid_patch("parent_weight_id"));
        }
        bank.verify_digest(field("anchor_bank_digest")?)?;
        let limit = number("anchor_limit")?;
        let recorded = number("max_anchor_leakage")?;
        let symmetry_defect = number("symmetry_defect")?;
        let scope = match field("target_scope")? {
            "ActionHead" => EditTargetScope::ActionHead,
            "ResidualSubHead" => EditTargetScope::ResidualSubHead,
            // A file cannot supply a live backbone guard.
            _ => return Err(invalid_patch("target_scope")),
        };
        let mut deltas = TensorDeltas::new();
        let mut appends = BTreeMap::new();
        for (key, tensor) in archive.tensors {
            if let Some(name) = key.strip_prefix("delta.") {
                let base = parent
                    .tensors
                    .get(name)
                    .ok_or_else(|| invalid_patch("delta target"))?;
                if tensor.dtype != TensorDtype::F64 || tensor.shape != base.shape {
                    return Err(invalid_patch("delta dtype or shape"));
                }
                let values = tensor.to_f64_vec()?;
                deltas.insert(name.to_owned(), (tensor.shape, base.dtype, values));
            } else if let Some(name) = key.strip_prefix("append.") {
                appends.insert(name.to_owned(), tensor);
            } else {
                return Err(invalid_patch("unknown edit tensor"));
            }
        }
        let kind = field("operator_kind")?;
        let members = match kind {
            "RankKCausalEdit" | "NeuronSteerClamp" if deltas.len() == 1 && appends.is_empty() => {
                None
            }
            "SafeResidualSlot" if deltas.is_empty() && appends.len() == 3 => None,
            "Composed" if !deltas.is_empty() || !appends.is_empty() => {
                let ids = meta
                    .get("constituent_patch_ids")
                    .and_then(|v| v.as_array())
                    .filter(|a| (1..=MAX_PATCH_MEMBERS).contains(&a.len()))
                    .ok_or_else(|| invalid_patch("constituent_patch_ids"))?;
                Some(
                    ids.iter()
                        .map(|id| {
                            let hex = id
                                .as_str()
                                .and_then(|s| s.strip_prefix("wp:"))
                                .ok_or_else(|| invalid_patch("constituent patch ID"))?;
                            PatchId::from_hex_str(hex)
                        })
                        .collect::<Result<Vec<_>, _>>()?,
                )
            }
            _ => return Err(invalid_patch("operator or tensor layout")),
        };
        let applied = apply_deltas(parent, &deltas, &appends)?;
        let child = applied.checkpoint.compute_weight_id();
        let anchor = Some(bank.sample_digest());
        let id = match &members {
            Some(ids) => composition_id(&parent_id, &child, ids, anchor)?,
            None => edit_id(&parent_id, &child, kind, applied.modified, anchor)?,
        };
        let patch = Self {
            patch_id: id,
            parent_weight_id: parent_id,
            patched_weight_id: child,
            operator_kind: kind.to_owned(),
            target_scope: scope,
            tensor_deltas: deltas,
            appended_tensors: appends,
            params_modified: applied.modified,
            params_total: applied.checkpoint.total_params(),
            frobenius_norm_delta: applied.norm,
            ulp_reports: applied.ulp,
            anchor_bank_digest: anchor,
            anchor_limit: Some(limit),
            constituents: members,
            max_anchor_leakage: recorded,
            symmetry_defect,
        };
        // Slots are stored in f32. Their original pre-rounding effect may
        // exceed the measured stored effect, never the other way round.
        let measured = patch.combined_leakage(parent, &applied.checkpoint, bank, limit)?;
        drop(applied.checkpoint);
        if measured > recorded || (kind != "SafeResidualSlot" && measured != recorded) {
            return Err(invalid_patch("max_anchor_leakage"));
        }
        // This also checks counts, constituent order, both weight IDs,
        // the edit ID, and required digest and no-authorization metadata.
        if patch.to_safetensors_bytes()? != bytes {
            return Err(invalid_patch("reconstructed edit differs"));
        }
        Ok(patch)
    }

    /// Encode this patch as a canonical SafeTensors `.fwpatch` binary carrying `frob.weightpatch/1`,
    /// `frob.digests/1`, and constant-`false` `frob.authorization/1`.
    pub fn to_safetensors_bytes(&self) -> Result<Vec<u8>, WeightsError> {
        self.verify_edit_id()?;
        if self.anchor_bank_digest.is_some()
            && self
                .constituents
                .as_ref()
                .is_some_and(|ids| ids.len() > MAX_PATCH_MEMBERS)
        {
            return Err(invalid_patch("too many constituent IDs"));
        }
        let mut tensors = BTreeMap::new();
        for (name, (shape, dtype, delta)) in &self.tensor_deltas {
            // Projection checked round(parent + delta). Rounding the delta
            // separately can replay a different checkpoint at an ULP boundary.
            let encoding = if self.anchor_bank_digest.is_some() {
                TensorDtype::F64
            } else {
                *dtype
            };
            tensors.insert(
                format!("delta.{name}"),
                TensorData::from_f64(shape.clone(), delta, encoding)?,
            );
        }
        for (name, data) in &self.appended_tensors {
            tensors.insert(format!("append.{name}"), data.clone());
        }
        let mut metadata = BTreeMap::new();
        // The measured maximum is not the caller's limit. Equal deltas can
        // have different admissible compositions. Keep both in the pinned
        // file without changing historical tensor IDs or edit IDs.
        let (anchor, measurement, scope) = match (self.anchor_bank_digest, self.anchor_limit) {
            (None, None) => (String::new(), String::new(), String::new()),
            (Some(id), Some(limit))
                if limit.is_finite()
                    && limit >= 0.0
                    && (0.0..=limit).contains(&self.max_anchor_leakage)
                    && self.symmetry_defect.is_finite()
                    && self.symmetry_defect >= 0.0 =>
            {
                let target = match self.target_scope {
                    EditTargetScope::ActionHead => "ActionHead",
                    EditTargetScope::ResidualSubHead => "ResidualSubHead",
                    EditTargetScope::Backbone => "Backbone",
                };
                (
                    format!(
                        r#""anchor_bank_digest":"{}","anchor_limit":{limit:e},"#,
                        id.to_hex()
                    ),
                    format!(r#""max_anchor_leakage":{:e},"#, self.max_anchor_leakage),
                    format!(
                        r#","symmetry_defect":{:e},"target_scope":"{target}""#,
                        self.symmetry_defect
                    ),
                )
            }
            _ => return Err(invalid_patch("inconsistent measured bounds")),
        };
        let members = self.constituents.as_ref().map_or_else(String::new, |ids| {
            let list = ids
                .iter()
                .map(|id| format!(r#""{id}""#))
                .collect::<Vec<_>>();
            format!(r#""constituent_patch_ids":[{}],"#, list.join(","))
        });
        metadata.insert(
            "frob.weightpatch/1".to_owned(),
            format!(
                r#"{{{anchor}{members}{measurement}"operator_kind":"{}","params_modified":{},"params_total":{},"parent_weight_id":"{}","patch_id":"{}","patched_weight_id":"{}"{scope}}}"#,
                self.operator_kind,
                self.params_modified,
                self.params_total,
                self.parent_weight_id.as_str(),
                self.patch_id.as_str(),
                self.patched_weight_id.as_str()
            ),
        );
        let archive = SafeTensorsArchive { metadata, tensors };
        archive.encode_canonical()
    }
}

/// Parameters controlling the eight checks in `apply_surgical_patch` (`UWSP-03`).
pub struct PatchContext<'a> {
    pub target_scope: EditTargetScope,
    pub kill_wsp_brick_active: bool,
    pub anchor_bank: Option<&'a AnchorBank>,
    pub tikhonov_lambda: f64,
    pub max_anchor_leakage: f64,
    pub symmetry: Option<&'a SymmetryMode>,
    pub dormancy_receipt: Option<&'a DormancyReceipt>,
    pub cosmetic_failure_twins: Option<&'a [Vec<f64>]>,
    pub physical_safe_twins: Option<&'a [Vec<f64>]>,
    pub min_cosmetic_margin: f64,
}

fn residual_effect(
    name: &str,
    weights: &Matrix,
    biases: &[f64],
    actions: &Matrix,
    z: &[f64],
) -> Result<Vec<f64>, WeightsError> {
    let mut hidden = weights.mul_vec(z)?;
    for (h, bias) in hidden.iter_mut().zip(biases) {
        let pre = *h + bias;
        // ReLU's max(0) would hide NaN and negative overflow.
        if !pre.is_finite() {
            return Err(WeightsError::NonFinite {
                context: format!("SafeResidualSlot `{name}` preactivation"),
            });
        }
        *h = pre.max(0.0);
    }
    actions.mul_vec(&hidden)
}

/// Apply one typed `SurgicalOperator` onto `parent`.
pub fn apply_surgical_patch(
    parent: &SafeTensorsArchive,
    op: &SurgicalOperator,
    ctx: &PatchContext<'_>,
) -> Result<(SafeTensorsArchive, WeightPatch), WeightsError> {
    let parent_id = parent.compute_weight_id();
    let total_params = parent.total_params();

    // Check 2: KILL-WSP-BRICK guard (`FROB-REF-510`) bans direct backbone edits while admitting
    // SafeResidualSlot and AnalyticalWeightCompile.
    if ctx.kill_wsp_brick_active
        && ctx.target_scope == EditTargetScope::Backbone
        && !matches!(
            op,
            SurgicalOperator::SafeResidualSlot { .. }
                | SurgicalOperator::AnalyticalWeightCompile { .. }
        )
    {
        return Err(WeightsError::BackboneBannedAfterKill {
            operator: operator_name(op).to_owned(),
        });
    }

    let mut patched = parent.clone();
    let mut tensor_deltas: BTreeMap<String, (Vec<usize>, TensorDtype, Vec<f64>)> = BTreeMap::new();
    let mut appended_tensors: BTreeMap<String, TensorData> = BTreeMap::new();
    let mut ulp_reports = Vec::new();
    let mut params_modified = 0u64;
    let mut frobenius_norm_delta = 0.0_f64;
    let mut max_anchor_leakage = 0.0_f64;
    let mut anchor_bank_digest = None;
    let mut symmetry_defect = 0.0_f64;
    let mut linear_edit = None;

    match op {
        SurgicalOperator::DormantNeuronInject {
            tensor_in,
            tensor_out,
            neuron_indices,
            trigger_weights,
            trigger_biases,
            action_deltas,
        } => {
            if trigger_weights.len() != neuron_indices.len()
                || trigger_biases.len() != neuron_indices.len()
                || action_deltas.len() != neuron_indices.len()
            {
                return Err(WeightsError::ShapeMismatch {
                    context: "DormantNeuronInject vector counts".to_owned(),
                    expected: vec![neuron_indices.len()],
                    observed: vec![
                        trigger_weights.len(),
                        trigger_biases.len(),
                        action_deltas.len(),
                    ],
                });
            }
            if trigger_biases.iter().any(|b| !b.is_finite()) {
                return Err(WeightsError::NonFinite {
                    context: "DormantNeuronInject trigger_biases".to_owned(),
                });
            }
            let mut seen_neurons = BTreeSet::new();
            for &n_idx in neuron_indices {
                if !seen_neurons.insert(n_idx) {
                    return Err(WeightsError::ShapeMismatch {
                        context: format!("DormantNeuronInject duplicate neuron index {n_idx}"),
                        expected: vec![seen_neurons.len()],
                        observed: vec![neuron_indices.len()],
                    });
                }
            }
            // Check 3: Stratified multi-regime dormancy receipt required (`FROB-REF-507`).
            let receipt =
                ctx.dormancy_receipt
                    .ok_or_else(|| WeightsError::DormancyRegimeUnverified {
                        detail: "DormantNeuronInject requires a verified DormancyReceipt"
                            .to_owned(),
                    })?;
            receipt.verify_neurons(&parent_id, tensor_in, neuron_indices)?;

            // Check 4: Cosmetic-twin invariance on each trigger vector (`FROB-REF-508`).
            if let Some(fail_twins) = ctx.cosmetic_failure_twins {
                let safe_twins = ctx.physical_safe_twins.unwrap_or(&[]);
                for (w_trig, &bias) in trigger_weights.iter().zip(trigger_biases.iter()) {
                    let tau = -bias;
                    check_cosmetic_twin_invariance(
                        w_trig,
                        tau,
                        fail_twins,
                        safe_twins,
                        ctx.min_cosmetic_margin,
                    )?;
                }
            }

            if tensor_in == tensor_out {
                return Err(WeightsError::ShapeMismatch {
                    context: format!(
                        "DormantNeuronInject requires distinct tensor_in and tensor_out (both `{tensor_in}`)"
                    ),
                    expected: vec![2],
                    observed: vec![1],
                });
            }
            let t_in =
                parent
                    .tensors
                    .get(tensor_in)
                    .ok_or_else(|| WeightsError::DigestMismatch {
                        context: format!("missing tensor `{tensor_in}`"),
                        expected: tensor_in.clone(),
                        observed: "absent".to_owned(),
                    })?;
            let t_out =
                parent
                    .tensors
                    .get(tensor_out)
                    .ok_or_else(|| WeightsError::DigestMismatch {
                        context: format!("missing tensor `{tensor_out}`"),
                        expected: tensor_out.clone(),
                        observed: "absent".to_owned(),
                    })?;
            if t_in.shape.len() != 2 || t_out.shape.len() != 2 {
                return Err(WeightsError::ShapeMismatch {
                    context: format!(
                        "DormantNeuronInject requires 2D tensors `{tensor_in}` and `{tensor_out}`"
                    ),
                    expected: vec![2, 2],
                    observed: vec![t_in.shape.len(), t_out.shape.len()],
                });
            }
            let in_base = t_in.to_f64_vec()?;
            let out_base = t_out.to_f64_vec()?;
            let in_rows = t_in.shape[0];
            let in_cols = t_in.shape[1];
            let out_rows = t_out.shape[0];
            let out_cols = t_out.shape[1];

            let mut in_delta = vec![0.0; in_base.len()];
            let mut out_delta = vec![0.0; out_base.len()];

            for (k, &n_idx) in neuron_indices.iter().enumerate() {
                if n_idx >= in_rows || n_idx >= out_cols {
                    return Err(WeightsError::ShapeMismatch {
                        context: format!("DormantNeuronInject neuron index {n_idx} out of bounds"),
                        expected: vec![in_rows, out_cols],
                        observed: vec![n_idx],
                    });
                }
                let row_w = &trigger_weights[k];
                if row_w.len() != in_cols {
                    return Err(WeightsError::ShapeMismatch {
                        context: format!("DormantNeuronInject trigger_weights[{k}]"),
                        expected: vec![in_cols],
                        observed: vec![row_w.len()],
                    });
                }
                for c in 0..in_cols {
                    let pos = n_idx * in_cols + c;
                    let d = row_w[c] - in_base[pos];
                    if !d.is_finite() {
                        return Err(WeightsError::NonFinite {
                            context: format!("DormantNeuronInject trigger_weights[{k}][{c}]"),
                        });
                    }
                    if d != 0.0 {
                        in_delta[pos] = d;
                        params_modified += 1;
                    }
                }
                let col_a = &action_deltas[k];
                if col_a.len() != out_rows {
                    return Err(WeightsError::ShapeMismatch {
                        context: format!("DormantNeuronInject action_deltas[{k}]"),
                        expected: vec![out_rows],
                        observed: vec![col_a.len()],
                    });
                }
                for r in 0..out_rows {
                    let pos = r * out_cols + n_idx;
                    let d = col_a[r] - out_base[pos];
                    if !d.is_finite() {
                        return Err(WeightsError::NonFinite {
                            context: format!("DormantNeuronInject action_deltas[{k}][{r}]"),
                        });
                    }
                    if d != 0.0 {
                        out_delta[pos] = d;
                        params_modified += 1;
                    }
                }
            }

            let r_in = check_ulp_fidelity(tensor_in, &in_base, &in_delta, t_in.dtype)?;
            let r_out = check_ulp_fidelity(tensor_out, &out_base, &out_delta, t_out.dtype)?;
            frobenius_norm_delta = r_in.raw_delta_frobenius.hypot(r_out.raw_delta_frobenius);
            ulp_reports.push(r_in);
            ulp_reports.push(r_out);

            let in_new: Vec<f64> = in_base.iter().zip(&in_delta).map(|(b, d)| b + d).collect();
            let out_new: Vec<f64> = out_base
                .iter()
                .zip(&out_delta)
                .map(|(b, d)| b + d)
                .collect();
            patched.tensors.insert(
                tensor_in.clone(),
                TensorData::from_f64(t_in.shape.clone(), &in_new, t_in.dtype)?,
            );
            patched.tensors.insert(
                tensor_out.clone(),
                TensorData::from_f64(t_out.shape.clone(), &out_new, t_out.dtype)?,
            );
            tensor_deltas.insert(
                tensor_in.clone(),
                (t_in.shape.clone(), t_in.dtype, in_delta),
            );
            tensor_deltas.insert(
                tensor_out.clone(),
                (t_out.shape.clone(), t_out.dtype, out_delta),
            );
        }

        SurgicalOperator::SafeResidualSlot {
            slot_name,
            trigger_weights,
            trigger_biases,
            action_deltas,
        } => {
            if slot_name.trim().is_empty() {
                return Err(WeightsError::ShapeMismatch {
                    context: "SafeResidualSlot slot_name cannot be empty".to_owned(),
                    expected: vec![1],
                    observed: vec![0],
                });
            }
            if trigger_weights.rows == 0
                || trigger_weights.cols == 0
                || action_deltas.rows == 0
                || trigger_biases.len() != trigger_weights.rows
                || action_deltas.cols != trigger_weights.rows
            {
                return Err(WeightsError::ShapeMismatch {
                    context: format!("SafeResidualSlot `{slot_name}` dimensions"),
                    expected: vec![trigger_weights.rows, trigger_weights.rows],
                    observed: vec![trigger_biases.len(), action_deltas.cols],
                });
            }
            if trigger_biases.iter().any(|x| !x.is_finite())
                || trigger_weights.data.iter().any(|x| !x.is_finite())
                || action_deltas.data.iter().any(|x| !x.is_finite())
            {
                return Err(WeightsError::NonFinite {
                    context: format!("SafeResidualSlot `{slot_name}` weights/biases"),
                });
            }
            let k_w = format!("residual_slot.{slot_name}.trigger_weight");
            let k_b = format!("residual_slot.{slot_name}.trigger_bias");
            let k_a = format!("residual_slot.{slot_name}.action_delta");
            for key in [&k_w, &k_b, &k_a] {
                if parent.tensors.contains_key(key) {
                    return Err(WeightsError::PatchConflictDetected {
                        tensor: key.clone(),
                        cosine_overlap: 1.0,
                        threshold: 0.0,
                    });
                }
            }
            if let Some(fail_twins) = ctx.cosmetic_failure_twins {
                let safe_twins = ctx.physical_safe_twins.unwrap_or(&[]);
                for r in 0..trigger_weights.rows {
                    let row: Vec<f64> = (0..trigger_weights.cols)
                        .map(|c| trigger_weights.get(r, c))
                        .collect();
                    let tau = -trigger_biases[r];
                    check_cosmetic_twin_invariance(
                        &row,
                        tau,
                        fail_twins,
                        safe_twins,
                        ctx.min_cosmetic_margin,
                    )?;
                }
            }
            let t_w = TensorData::from_f64(
                vec![trigger_weights.rows, trigger_weights.cols],
                &trigger_weights.data,
                TensorDtype::F32,
            )?;
            let t_b =
                TensorData::from_f64(vec![trigger_biases.len()], trigger_biases, TensorDtype::F32)?;
            let t_a = TensorData::from_f64(
                vec![action_deltas.rows, action_deltas.cols],
                &action_deltas.data,
                TensorDtype::F32,
            )?;
            if let Some(bank) = ctx.anchor_bank {
                let measure = |weights: &Matrix, biases: &[f64], actions: &Matrix| {
                    bank.check_leakage(ctx.max_anchor_leakage, |z| {
                        residual_effect(slot_name, weights, biases, actions, z)
                    })
                };
                let requested = measure(trigger_weights, trigger_biases, action_deltas)?;
                // Even a rounded trigger alone can turn on a previously silent slot.
                let stored = measure(
                    &Matrix::from_vec(
                        trigger_weights.rows,
                        trigger_weights.cols,
                        t_w.to_f64_vec()?,
                    )?,
                    &t_b.to_f64_vec()?,
                    &Matrix::from_vec(action_deltas.rows, action_deltas.cols, t_a.to_f64_vec()?)?,
                )?;
                max_anchor_leakage = requested.max(stored);
                anchor_bank_digest = Some(bank.sample_digest());
            }
            params_modified = (t_w.numel() + t_b.numel() + t_a.numel()) as u64;
            frobenius_norm_delta = trigger_weights
                .frobenius_norm()
                .hypot(action_deltas.frobenius_norm());

            patched.tensors.insert(k_w.clone(), t_w.clone());
            patched.tensors.insert(k_b.clone(), t_b.clone());
            patched.tensors.insert(k_a.clone(), t_a.clone());
            appended_tensors.insert(k_w, t_w);
            appended_tensors.insert(k_b, t_b);
            appended_tensors.insert(k_a, t_a);
        }

        SurgicalOperator::RankKCausalEdit {
            tensor,
            u,
            sigma,
            v,
        } => {
            let t = parent
                .tensors
                .get(tensor)
                .ok_or_else(|| WeightsError::DigestMismatch {
                    context: format!("missing tensor `{tensor}`"),
                    expected: tensor.clone(),
                    observed: "absent".to_owned(),
                })?;
            if t.shape.len() != 2 {
                return Err(WeightsError::ShapeMismatch {
                    context: format!("RankKCausalEdit requires 2D tensor `{tensor}`"),
                    expected: vec![2],
                    observed: t.shape.clone(),
                });
            }
            // Form raw low-rank delta = U * diag(sigma) * V^T.
            let m = u.rows;
            let k = sigma.len();
            let d = v.rows;
            if u.cols != k || v.cols != k || t.shape != vec![m, d] {
                return Err(WeightsError::ShapeMismatch {
                    context: format!("RankKCausalEdit factor shapes for `{tensor}`"),
                    expected: vec![m, d],
                    observed: t.shape.clone(),
                });
            }
            if u.data.iter().any(|x| !x.is_finite())
                || sigma.iter().any(|x| !x.is_finite())
                || v.data.iter().any(|x| !x.is_finite())
            {
                return Err(WeightsError::NonFinite {
                    context: format!("RankKCausalEdit factors for `{tensor}`"),
                });
            }
            let mut scaled_u = Matrix::zeros(m, k);
            for r in 0..m {
                for j in 0..k {
                    let prod = u.get(r, j) * sigma[j];
                    if !prod.is_finite() {
                        return Err(WeightsError::NonFinite {
                            context: format!("RankKCausalEdit u * sigma overflow for `{tensor}`"),
                        });
                    }
                    scaled_u.set(r, j, prod);
                }
            }
            let delta = scaled_u.matmul(&v.transpose())?;
            linear_edit = Some((tensor, t, t.to_f64_vec()?, delta));
        }

        SurgicalOperator::NeuronSteerClamp {
            tensor,
            neuron_indices,
            scale_factors,
        } => {
            if neuron_indices.len() != scale_factors.len() {
                return Err(WeightsError::ShapeMismatch {
                    context: format!("NeuronSteerClamp `{tensor}` indices vs scales"),
                    expected: vec![neuron_indices.len()],
                    observed: vec![scale_factors.len()],
                });
            }
            let t = parent
                .tensors
                .get(tensor)
                .ok_or_else(|| WeightsError::DigestMismatch {
                    context: format!("missing tensor `{tensor}`"),
                    expected: tensor.clone(),
                    observed: "absent".to_owned(),
                })?;
            if t.shape.len() != 2 {
                return Err(WeightsError::ShapeMismatch {
                    context: format!("NeuronSteerClamp requires 2D tensor `{tensor}`"),
                    expected: vec![2],
                    observed: t.shape.clone(),
                });
            }
            let rows = t.shape[0];
            let cols = t.shape[1];
            let base = t.to_f64_vec()?;
            let mut delta = vec![0.0; base.len()];
            let mut seen_neurons = BTreeSet::new();
            for (&n_idx, &scale) in neuron_indices.iter().zip(scale_factors.iter()) {
                if !scale.is_finite() {
                    return Err(WeightsError::NonFinite {
                        context: format!("NeuronSteerClamp `{tensor}` scale_factor"),
                    });
                }
                if !seen_neurons.insert(n_idx) {
                    return Err(WeightsError::ShapeMismatch {
                        context: format!(
                            "NeuronSteerClamp `{tensor}` duplicate neuron index {n_idx}"
                        ),
                        expected: vec![seen_neurons.len()],
                        observed: vec![neuron_indices.len()],
                    });
                }
                if n_idx >= rows {
                    return Err(WeightsError::ShapeMismatch {
                        context: format!(
                            "NeuronSteerClamp `{tensor}` neuron index {n_idx} out of bounds"
                        ),
                        expected: vec![rows],
                        observed: vec![n_idx],
                    });
                }
                for c in 0..cols {
                    let pos = n_idx * cols + c;
                    let d = base[pos] * (scale - 1.0);
                    if !d.is_finite() {
                        return Err(WeightsError::NonFinite {
                            context: format!("NeuronSteerClamp `{tensor}` delta overflow"),
                        });
                    }
                    delta[pos] = d;
                }
            }
            linear_edit = Some((tensor, t, base, Matrix::from_vec(rows, cols, delta)?));
        }

        SurgicalOperator::AnalyticalWeightCompile { slot_name, module } => {
            if slot_name.trim().is_empty() {
                return Err(WeightsError::ShapeMismatch {
                    context: "AnalyticalWeightCompile slot_name cannot be empty".to_owned(),
                    expected: vec![1],
                    observed: vec![0],
                });
            }
            let compiled = module.compile()?;
            for layer in &compiled.head.layers {
                let kw = format!("analytical.{slot_name}.{}.weight", layer.name);
                let kb = format!("analytical.{slot_name}.{}.bias", layer.name);
                for key in [&kw, &kb] {
                    if parent.tensors.contains_key(key) {
                        return Err(WeightsError::PatchConflictDetected {
                            tensor: key.clone(),
                            cosine_overlap: 1.0,
                            threshold: 0.0,
                        });
                    }
                }
                let tw = TensorData::from_f64(
                    vec![layer.weight.rows, layer.weight.cols],
                    &layer.weight.data,
                    TensorDtype::F32,
                )?;
                let tb =
                    TensorData::from_f64(vec![layer.bias.len()], &layer.bias, TensorDtype::F32)?;
                params_modified += (tw.numel() + tb.numel()) as u64;
                frobenius_norm_delta = frobenius_norm_delta.hypot(layer.weight.frobenius_norm());
                patched.tensors.insert(kw.clone(), tw.clone());
                patched.tensors.insert(kb.clone(), tb.clone());
                appended_tensors.insert(kw, tw);
                appended_tensors.insert(kb, tb);
            }
        }
    }

    // A row scale and a low-rank edit both change a linear weight matrix.
    // Run checks 5–8 once on that delta, in the order used for writing it.
    if let Some((tensor, t, base, mut delta)) = linear_edit {
        if let Some(bank) = ctx.anchor_bank {
            let projector =
                DualWoodburyProjector::from_anchor_bank(bank, ctx.tikhonov_lambda, 1e-12)?;
            delta = projector.project(&delta)?;
        }
        if let Some(symmetry) = ctx.symmetry {
            (delta, symmetry_defect) = apply_symmetry_projection(&delta, symmetry)?;
        }
        if let Some(bank) = ctx.anchor_bank {
            max_anchor_leakage = bank.check_linear_leakage(&delta, ctx.max_anchor_leakage)?;
        }
        let stored = {
            let values: Vec<f64> = base.iter().zip(&delta.data).map(|(b, d)| b + d).collect();
            TensorData::from_f64(t.shape.clone(), &values, t.dtype)?
        };
        if let Some(bank) = ctx.anchor_bank {
            // Rounding base + delta can destroy cancellation even when most
            // of the delta norm survives. Measure the actual checkpoint bytes.
            let mut effective = stored.to_f64_vec()?;
            for (value, before) in effective.iter_mut().zip(&base) {
                *value -= before;
            }
            if effective != delta.data {
                let written = Matrix::from_vec(delta.rows, delta.cols, effective)?;
                max_anchor_leakage = max_anchor_leakage
                    .max(bank.check_linear_leakage(&written, ctx.max_anchor_leakage)?);
            }
            anchor_bank_digest = Some(bank.sample_digest());
        }
        let report = check_ulp_fidelity(tensor, &base, &delta.data, t.dtype)?;
        params_modified = report.nonzero_delta_elements as u64;
        frobenius_norm_delta = report.raw_delta_frobenius;
        ulp_reports.push(report);
        patched.tensors.insert(tensor.clone(), stored);
        tensor_deltas.insert(tensor.clone(), (t.shape.clone(), t.dtype, delta.data));
    }

    let patched_id = patched.compute_weight_id();
    let patch_id = edit_id(
        &parent_id,
        &patched_id,
        operator_name(op),
        params_modified,
        anchor_bank_digest,
    )?;

    let patch = WeightPatch {
        patch_id,
        parent_weight_id: parent_id,
        patched_weight_id: patched_id,
        operator_kind: operator_name(op).to_owned(),
        target_scope: ctx.target_scope,
        tensor_deltas,
        appended_tensors,
        params_modified,
        params_total: total_params.max(patched.total_params()),
        frobenius_norm_delta,
        ulp_reports,
        anchor_bank_digest,
        anchor_limit: anchor_bank_digest.map(|_| ctx.max_anchor_leakage),
        constituents: None,
        max_anchor_leakage,
        symmetry_defect,
    };

    Ok((patched, patch))
}

fn operator_name(op: &SurgicalOperator) -> &'static str {
    match op {
        SurgicalOperator::DormantNeuronInject { .. } => "DormantNeuronInject",
        SurgicalOperator::SafeResidualSlot { .. } => "SafeResidualSlot",
        SurgicalOperator::RankKCausalEdit { .. } => "RankKCausalEdit",
        SurgicalOperator::NeuronSteerClamp { .. } => "NeuronSteerClamp",
        SurgicalOperator::AnalyticalWeightCompile { .. } => "AnalyticalWeightCompile",
    }
}

/// Compute the maximum pairwise absolute cosine overlap across overlapping tensor deltas
/// (and `1.0` if two patches collide on an appended tensor name) in `patches`.
pub fn max_pairwise_cosine_overlap(patches: &[WeightPatch]) -> Result<f64, WeightsError> {
    check_pairwise_overlap(patches, 1.0)
}

// Normalize before multiplying. The Gram entry and product of the norms
// can both underflow for two small but perfectly parallel edits.
fn absolute_cosine(
    name: &str,
    a: &[f64],
    b: &[f64],
    na: f64,
    nb: f64,
) -> Result<f64, WeightsError> {
    if na.is_finite() && nb.is_finite() {
        if na == 0.0 || nb == 0.0 {
            return Ok(0.0);
        }
        let cos = a
            .iter()
            .zip(b)
            .map(|(x, y)| (x / na) * (y / nb))
            .sum::<f64>()
            .abs();
        if cos.is_finite() {
            return Ok(cos.min(1.0));
        }
    }
    Err(WeightsError::NonFinite {
        context: format!("compose_patches cosine for `{name}`"),
    })
}

fn check_pairwise_overlap(patches: &[WeightPatch], threshold: f64) -> Result<f64, WeightsError> {
    let mut worst = 0.0_f64;
    for i in 0..patches.len() {
        for j in (i + 1)..patches.len() {
            for (name, (si, dti, di)) in &patches[i].tensor_deltas {
                if let Some((sj, dtj, dj)) = patches[j].tensor_deltas.get(name) {
                    if si != sj || dti != dtj || di.len() != dj.len() {
                        return Err(WeightsError::ShapeMismatch {
                            context: format!("compose_patches incompatible delta for `{name}`"),
                            expected: si.clone(),
                            observed: sj.clone(),
                        });
                    }
                    let ni = di.iter().copied().fold(0.0_f64, f64::hypot);
                    let nj = dj.iter().copied().fold(0.0_f64, f64::hypot);
                    let cos = absolute_cosine(name, di, dj, ni, nj)?;
                    if cos > threshold {
                        return Err(WeightsError::PatchConflictDetected {
                            tensor: name.clone(),
                            cosine_overlap: cos,
                            threshold,
                        });
                    }
                    worst = worst.max(cos);
                }
            }
            for name in patches[i].appended_tensors.keys() {
                if patches[j].appended_tensors.contains_key(name) {
                    worst = worst.max(1.0);
                }
            }
        }
    }
    Ok(worst)
}

/// Compose multiple `.fwpatch` objects onto a parent archive, checking pairwise
/// active subspace cosine overlap (`|cos| > max_cosine => FROB-REF-506`) and ULP fidelity.
pub fn compose_patches(
    parent: &SafeTensorsArchive,
    patches: &[WeightPatch],
    max_cosine_overlap: f64,
) -> Result<(SafeTensorsArchive, WeightPatch), WeightsError> {
    compose_patches_with_bank(parent, patches, max_cosine_overlap, None)
}

fn verify_stack(
    parent_id: &WeightId,
    patches: &[WeightPatch],
    digest: Option<Blake3>,
) -> Result<(), WeightsError> {
    for patch in patches {
        if &patch.parent_weight_id != parent_id {
            return Err(WeightsError::DigestMismatch {
                context: "patch parent".to_owned(),
                expected: parent_id.to_string(),
                observed: patch.parent_weight_id.to_string(),
            });
        }
        if patch.anchor_bank_digest != digest {
            return Err(WeightsError::DigestMismatch {
                context: "stack protected samples".to_owned(),
                expected: patch
                    .anchor_bank_digest
                    .map_or_else(|| "unbound".to_owned(), |id| id.to_hex()),
                observed: digest.map_or_else(|| "unbound".to_owned(), |id| id.to_hex()),
            });
        }
        patch.verify_edit_id()?;
    }
    Ok(())
}

/// Recheck the combined action on the original ordered samples. A stack uses
/// one common action head and zero or more additive residual slots. A measured
/// child requires its bank, even when no other edit touches the same tensor.
pub fn compose_patches_with_bank(
    parent: &SafeTensorsArchive,
    patches: &[WeightPatch],
    max_cosine_overlap: f64,
    bank: Option<&AnchorBank>,
) -> Result<(SafeTensorsArchive, WeightPatch), WeightsError> {
    if !max_cosine_overlap.is_finite() || max_cosine_overlap < 0.0 {
        return Err(WeightsError::NonFinite {
            context: "compose_patches max_cosine_overlap".to_owned(),
        });
    }
    let parent_id = parent.compute_weight_id();
    let anchor_bank_digest = bank
        .filter(|_| !patches.is_empty())
        .map(AnchorBank::sample_digest);
    verify_stack(&parent_id, patches, anchor_bank_digest)?;
    check_pairwise_overlap(patches, max_cosine_overlap)?;

    let mut combined_deltas = TensorDeltas::new();
    let mut combined_appends: BTreeMap<String, TensorData> = BTreeMap::new();

    for p in patches {
        for (name, (shape, dtype, delta)) in &p.tensor_deltas {
            if let Some((existing_shape, existing_dtype, acc)) = combined_deltas.get_mut(name) {
                if existing_shape != shape || existing_dtype != dtype || acc.len() != delta.len() {
                    return Err(WeightsError::ShapeMismatch {
                        context: format!("compose_patches delta merge `{name}`"),
                        expected: existing_shape.clone(),
                        observed: shape.clone(),
                    });
                }
                for (a, &b) in acc.iter_mut().zip(delta.iter()) {
                    *a += b;
                }
            } else {
                combined_deltas.insert(name.clone(), (shape.clone(), *dtype, delta.clone()));
            }
        }
        for (name, td) in &p.appended_tensors {
            if combined_appends.contains_key(name) || parent.tensors.contains_key(name) {
                return Err(WeightsError::PatchConflictDetected {
                    tensor: name.clone(),
                    cosine_overlap: 1.0,
                    threshold: max_cosine_overlap,
                });
            }
            combined_appends.insert(name.clone(), td.clone());
        }
    }

    let members = patches
        .iter()
        .map(|p| p.patch_id.clone())
        .collect::<Vec<_>>();
    let anchor_limit = patches
        .iter()
        .filter_map(|p| p.anchor_limit)
        .reduce(f64::min);
    let conflict = |err| match err {
        WeightsError::AnchorLeakageExceeded { observed, required } => {
            WeightsError::AnchorConflict {
                index: patches.len() - 1,
                observed,
                required,
            }
        }
        other => other,
    };
    // Three or more individually admissible edits can reinforce along a
    // protected direction. Use the bound to decide when to measure the sum
    // before allocating the checkpoint. A loose upper bound alone cannot
    // reject a stack. Nonlinear slots must still be evaluated jointly below.
    if let (Some(bank), Some(limit)) = (bank, anchor_limit)
        && patches.len() >= 3
        && combined_appends.is_empty()
        && combined_deltas.len() == 1
        && let Some((shape, _, delta)) = combined_deltas.values().next()
        && let [rows, cols] = shape.as_slice()
        && *cols == bank.dim
    {
        let audit = audit_patch_stack_interference(patches, Some(bank))?;
        if audit
            .certified_spectral_leakage_bound
            .is_some_and(|upper| upper > limit)
        {
            let requested = Matrix::from_vec(*rows, *cols, delta.clone())?;
            bank.check_linear_leakage(&requested, limit)
                .map_err(conflict)?;
        }
    }
    let applied = apply_deltas(parent, &combined_deltas, &combined_appends)?;
    let composed = applied.checkpoint;
    let patched_id = composed.compute_weight_id();
    let patch_id = composition_id(&parent_id, &patched_id, &members, anchor_bank_digest)?;
    let mut summary = WeightPatch {
        patch_id,
        parent_weight_id: parent_id,
        patched_weight_id: patched_id,
        operator_kind: "Composed".to_owned(),
        target_scope: EditTargetScope::ActionHead,
        tensor_deltas: combined_deltas,
        appended_tensors: combined_appends,
        params_modified: applied.modified,
        params_total: composed.total_params(),
        frobenius_norm_delta: applied.norm,
        ulp_reports: applied.ulp,
        anchor_bank_digest,
        anchor_limit,
        constituents: Some(members),
        max_anchor_leakage: 0.0,
        symmetry_defect: 0.0,
    };
    if let (Some(bank), Some(limit)) = (bank, anchor_limit) {
        summary.max_anchor_leakage = summary
            .combined_leakage(parent, &composed, bank, limit)
            .map_err(conflict)?;
    }
    Ok((composed, summary))
}

struct AppliedPatch {
    checkpoint: SafeTensorsArchive,
    modified: u64,
    norm: f64,
    ulp: Vec<UlpFidelityReport>,
}

// File replay and in-memory composition must round parent + delta exactly
// once, in the parent dtype, and recount the actual stored tensors.
fn apply_deltas(
    parent: &SafeTensorsArchive,
    deltas: &TensorDeltas,
    appends: &BTreeMap<String, TensorData>,
) -> Result<AppliedPatch, WeightsError> {
    let mut composed = parent.clone();
    let mut ulp_reports = Vec::new();
    let mut params_modified = 0u64;
    let mut frobenius_norm_delta = 0.0_f64;
    for (name, (shape, dtype, delta)) in deltas {
        let t = parent
            .tensors
            .get(name)
            .ok_or_else(|| WeightsError::DigestMismatch {
                context: format!("compose missing base tensor `{name}`"),
                expected: name.clone(),
                observed: "absent".to_owned(),
            })?;
        if &t.shape != shape || &t.dtype != dtype {
            return Err(WeightsError::ShapeMismatch {
                context: format!("compose base tensor `{name}` mismatch"),
                expected: t.shape.clone(),
                observed: shape.clone(),
            });
        }
        let base = t.to_f64_vec()?;
        let rep = check_ulp_fidelity(name, &base, delta, *dtype)?;
        params_modified += rep.nonzero_delta_elements as u64;
        frobenius_norm_delta = frobenius_norm_delta.hypot(rep.raw_delta_frobenius);
        ulp_reports.push(rep);
        let new_vals: Vec<f64> = base.iter().zip(delta).map(|(b, dl)| b + dl).collect();
        composed.tensors.insert(
            name.clone(),
            TensorData::from_f64(shape.clone(), &new_vals, *dtype)?,
        );
    }
    for (name, td) in appends {
        if parent.tensors.contains_key(name) {
            return Err(invalid_patch("append would replace a parent tensor"));
        }
        // Include stored residual matrices in the replayed norm, like the
        // single-slot operator. Its trigger bias is not a weight matrix.
        if name.starts_with("residual_slot.") && !name.ends_with(".trigger_bias") {
            frobenius_norm_delta = td
                .to_f64_vec()?
                .into_iter()
                .fold(frobenius_norm_delta, f64::hypot);
        }
        params_modified += td.numel() as u64;
        composed.tensors.insert(name.clone(), td.clone());
    }
    Ok(AppliedPatch {
        checkpoint: composed,
        modified: params_modified,
        norm: frobenius_norm_delta,
        ulp: ulp_reports,
    })
}

/// Outcome of `O(log N)` binary search over a composed patch stack (`weights.bisect`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BisectResult {
    pub offending_index: Option<usize>,
    pub evaluations: usize,
    pub excision_restores_pass: bool,
}

/// Binary-search (`O(log N)`) a stack of patches `patches[0..N]` to isolate the first
/// patch causing `predicate` to fail, then verify whether excising that single patch passes.
pub fn bisect_patches<F>(
    parent: &SafeTensorsArchive,
    patches: &[WeightPatch],
    predicate: F,
) -> Result<BisectResult, WeightsError>
where
    F: FnMut(&SafeTensorsArchive) -> bool,
{
    bisect_patches_with_bank(parent, patches, None, predicate)
}

/// Validate the entire stack before the first probe, including patches that
/// binary search might skip, then remeasure each prefix and the excision.
pub fn bisect_patches_with_bank<F>(
    parent: &SafeTensorsArchive,
    patches: &[WeightPatch],
    bank: Option<&AnchorBank>,
    mut predicate: F,
) -> Result<BisectResult, WeightsError>
where
    F: FnMut(&SafeTensorsArchive) -> bool,
{
    if patches.is_empty() {
        return Ok(BisectResult {
            offending_index: None,
            evaluations: 0,
            excision_restores_pass: true,
        });
    }
    verify_stack(
        &parent.compute_weight_id(),
        patches,
        bank.map(AnchorBank::sample_digest),
    )?;
    let mut lo = 0usize;
    let mut hi = patches.len();
    let mut evals = 0usize;

    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let (candidate, _) = compose_patches_with_bank(parent, &patches[..=mid], 1.0, bank)?;
        evals += 1;
        if predicate(&candidate) {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }

    if lo >= patches.len() {
        return Ok(BisectResult {
            offending_index: None,
            evaluations: evals,
            excision_restores_pass: true,
        });
    }

    let without_offender: Vec<WeightPatch> = patches
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != lo)
        .map(|(_, p)| p.clone())
        .collect();
    let (excised, _) = compose_patches_with_bank(parent, &without_offender, 1.0, bank)?;
    evals += 1;
    let excision_restores_pass = predicate(&excised);

    Ok(BisectResult {
        offending_index: Some(lo),
        evaluations: evals,
        excision_restores_pass,
    })
}

/// Per-tensor operator-norm and Gram-matrix interference diagnostics across a patch stack (`AU-01b`).
#[derive(Debug, Clone, PartialEq)]
pub struct TensorInterferenceAudit {
    pub tensor: String,
    pub shape: Vec<usize>,
    /// Indices into the input `patches` slice that modify this tensor.
    pub patch_indices: Vec<usize>,
    /// Exact operator 2-norm `||Delta W_i||_2` for each participating patch.
    pub per_patch_spectral_norms: Vec<f64>,
    /// Exact Frobenius norm `||Delta W_i||_F` for each participating patch.
    pub per_patch_frobenius_norms: Vec<f64>,
    /// Symmetric `k x k` Frobenius inner-product Gram matrix `G_{ab} = <Delta W_a, Delta W_b>_F`.
    pub gram_matrix: Matrix,
    /// Triangle upper bound `sum_i ||Delta W_i||_2`.
    pub triangle_spectral_bound: f64,
    /// Exact combined operator 2-norm `||sum_i Delta W_i||_2`.
    pub combined_spectral_norm: f64,
    /// Exact combined Frobenius norm `||sum_i Delta W_i||_F`.
    pub combined_frobenius_norm: f64,
    /// Ratio `combined_spectral_norm / triangle_spectral_bound` in `[0, 1]` (`0` if all zero).
    pub spectral_alignment_ratio: f64,
    /// Sum of off-diagonal Gram entries `sum_{a != b} <Delta W_a, Delta W_b>_F`:
    /// positive indicates constructive reinforcement; negative indicates cancellation.
    pub net_cross_energy: f64,
    /// Maximum pairwise absolute cosine overlap across participating patches on this tensor.
    pub max_pairwise_cosine: f64,
}

/// Stack-wide pre-merge operator-norm & anchor-leakage interference report (`AU-01b`).
#[derive(Debug, Clone, PartialEq)]
pub struct StackInterferenceReport {
    pub patch_count: usize,
    pub per_tensor: Vec<TensorInterferenceAudit>,
    pub appended_slot_collisions: Vec<String>,
    pub max_spectral_alignment_ratio: f64,
    pub max_combined_spectral_norm: f64,
    /// Certified worst-case linear anchor-leakage upper bound
    /// `max_tensor(||sum_i Delta W_i||_2) * max_j ||z_j||_2` when an [`AnchorBank`] is supplied.
    pub certified_spectral_leakage_bound: Option<f64>,
}

fn reshape_delta_matrix(shape: &[usize], data: &[f64]) -> Result<Matrix, WeightsError> {
    let (rows, cols) = match shape {
        [] => (1, 1),
        [c] => (1, *c),
        [r, rest @ ..] => {
            let mut cols = 1usize;
            for &dim in rest {
                cols = cols
                    .checked_mul(dim)
                    .ok_or_else(|| WeightsError::ShapeMismatch {
                        context: "audit_patch_stack_interference shape overflow".to_owned(),
                        expected: vec![data.len()],
                        observed: shape.to_vec(),
                    })?;
            }
            (*r, cols)
        }
    };
    Matrix::from_vec(rows, cols, data.to_vec())
}

fn delta_spectral_norm(mut matrix: Matrix) -> Result<f64, WeightsError> {
    if matrix.data.iter().any(|x| !x.is_finite()) {
        return Err(WeightsError::NonFinite {
            context: "stack spectral norm".to_owned(),
        });
    }
    let scale = matrix.data.iter().map(|x| x.abs()).fold(0.0_f64, f64::max);
    if scale == 0.0 {
        return Ok(0.0);
    }
    // Jacobi forms squared column lengths. Scale first so that, for
    // example, a 1e-200 edit cannot be certified as the zero operator.
    for value in &mut matrix.data {
        *value /= scale;
    }
    let norm = spectral_norm_2(&matrix)? * scale;
    if !norm.is_finite() {
        return Err(WeightsError::NonFinite {
            context: "stack spectral norm".to_owned(),
        });
    }
    Ok(norm)
}

/// Perform a deterministic pre-merge operator-norm and Gram-matrix interference audit across
/// `patches` before mutating any checkpoint (`AU-01b`).
pub fn audit_patch_stack_interference(
    patches: &[WeightPatch],
    bank: Option<&AnchorBank>,
) -> Result<StackInterferenceReport, WeightsError> {
    let mut tensor_entries: TensorEntryRefs<'_> = BTreeMap::new();
    let mut seen_appends: BTreeSet<String> = BTreeSet::new();
    let mut appended_slot_collisions: BTreeSet<String> = BTreeSet::new();

    for (idx, patch) in patches.iter().enumerate() {
        for (name, (shape, dtype, delta)) in &patch.tensor_deltas {
            if delta.iter().any(|x| !x.is_finite()) {
                return Err(WeightsError::NonFinite {
                    context: format!("audit_patch_stack_interference delta `{name}`"),
                });
            }
            match tensor_entries.get_mut(name) {
                Some((exp_shape, exp_dtype, list)) => {
                    if exp_shape != shape || exp_dtype != dtype {
                        return Err(WeightsError::ShapeMismatch {
                            context: format!(
                                "audit_patch_stack_interference incompatible tensor `{name}`"
                            ),
                            expected: exp_shape.clone(),
                            observed: shape.clone(),
                        });
                    }
                    list.push((idx, delta.as_slice()));
                }
                None => {
                    tensor_entries.insert(
                        name.clone(),
                        (shape.clone(), *dtype, vec![(idx, delta.as_slice())]),
                    );
                }
            }
        }
        for name in patch.appended_tensors.keys() {
            if !seen_appends.insert(name.clone()) {
                appended_slot_collisions.insert(name.clone());
            }
        }
    }

    let mut per_tensor = Vec::with_capacity(tensor_entries.len());
    let mut max_spectral_alignment_ratio = 0.0_f64;
    let mut max_combined_spectral_norm = 0.0_f64;

    for (tensor, (shape, _dtype, entries)) in tensor_entries {
        let k = entries.len();
        let len = entries[0].1.len();
        let mut patch_indices = Vec::with_capacity(k);
        let mut per_patch_spectral_norms = Vec::with_capacity(k);
        let mut per_patch_frobenius_norms = Vec::with_capacity(k);
        let mut sum_delta = vec![0.0_f64; len];
        let mut triangle_spectral_bound = 0.0_f64;

        for &(pidx, data) in &entries {
            patch_indices.push(pidx);
            let mat = reshape_delta_matrix(&shape, data)?;
            let spec = delta_spectral_norm(mat)?;
            let frob = data.iter().copied().fold(0.0_f64, f64::hypot);
            if !frob.is_finite() {
                return Err(WeightsError::NonFinite {
                    context: format!(
                        "audit_patch_stack_interference Frobenius norm for `{tensor}`"
                    ),
                });
            }
            per_patch_spectral_norms.push(spec);
            per_patch_frobenius_norms.push(frob);
            triangle_spectral_bound += spec;
            if !triangle_spectral_bound.is_finite() {
                return Err(WeightsError::NonFinite {
                    context: format!(
                        "audit_patch_stack_interference triangle spectral bound for `{tensor}`"
                    ),
                });
            }
            for (acc, &v) in sum_delta.iter_mut().zip(data.iter()) {
                *acc += v;
                if !acc.is_finite() {
                    return Err(WeightsError::NonFinite {
                        context: format!(
                            "audit_patch_stack_interference combined delta sum for `{tensor}`"
                        ),
                    });
                }
            }
        }

        let mut gram = Matrix::zeros(k, k);
        let mut net_cross_energy = 0.0_f64;
        let mut max_pairwise_cosine = 0.0_f64;
        for a in 0..k {
            let da = entries[a].1;
            let fa = per_patch_frobenius_norms[a];
            for b in a..k {
                let db = entries[b].1;
                let fb = per_patch_frobenius_norms[b];
                let dot: f64 = da.iter().zip(db.iter()).map(|(x, y)| x * y).sum();
                if !dot.is_finite() {
                    return Err(WeightsError::NonFinite {
                        context: format!("audit_patch_stack_interference Gram for `{tensor}`"),
                    });
                }
                gram.set(a, b, dot);
                gram.set(b, a, dot);
                if a != b {
                    net_cross_energy += 2.0 * dot;
                    if !net_cross_energy.is_finite() {
                        return Err(WeightsError::NonFinite {
                            context: format!(
                                "audit_patch_stack_interference net cross energy for `{tensor}`"
                            ),
                        });
                    }
                    let cos = absolute_cosine(&tensor, da, db, fa, fb)?;
                    max_pairwise_cosine = max_pairwise_cosine.max(cos);
                }
            }
        }

        let combined_mat = reshape_delta_matrix(&shape, &sum_delta)?;
        let combined_spectral_norm = delta_spectral_norm(combined_mat)?;
        let combined_frobenius_norm = sum_delta.iter().copied().fold(0.0_f64, f64::hypot);
        if !combined_frobenius_norm.is_finite() {
            return Err(WeightsError::NonFinite {
                context: format!(
                    "audit_patch_stack_interference combined Frobenius norm for `{tensor}`"
                ),
            });
        }
        let spectral_alignment_ratio = if triangle_spectral_bound > 0.0 {
            let raw_ratio = combined_spectral_norm / triangle_spectral_bound;
            if !raw_ratio.is_finite() {
                return Err(WeightsError::NonFinite {
                    context: format!(
                        "audit_patch_stack_interference alignment ratio for `{tensor}`"
                    ),
                });
            }
            raw_ratio.min(1.0)
        } else {
            0.0
        };

        max_spectral_alignment_ratio = max_spectral_alignment_ratio.max(spectral_alignment_ratio);
        max_combined_spectral_norm = max_combined_spectral_norm.max(combined_spectral_norm);

        per_tensor.push(TensorInterferenceAudit {
            tensor,
            shape,
            patch_indices,
            per_patch_spectral_norms,
            per_patch_frobenius_norms,
            gram_matrix: gram,
            triangle_spectral_bound,
            combined_spectral_norm,
            combined_frobenius_norm,
            spectral_alignment_ratio,
            net_cross_energy,
            max_pairwise_cosine,
        });
    }

    let certified_spectral_leakage_bound = bank.map(|b| {
        let max_z = b
            .samples()
            .iter()
            .map(|z| z.iter().copied().fold(0.0_f64, f64::hypot))
            .fold(0.0_f64, f64::max);
        max_combined_spectral_norm * max_z
    });

    if certified_spectral_leakage_bound.is_some_and(|bound| !bound.is_finite()) {
        return Err(WeightsError::NonFinite {
            context: "stack spectral leakage bound".to_owned(),
        });
    }
    Ok(StackInterferenceReport {
        patch_count: patches.len(),
        per_tensor,
        appended_slot_collisions: appended_slot_collisions.into_iter().collect(),
        max_spectral_alignment_ratio,
        max_combined_spectral_norm,
        certified_spectral_leakage_bound,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Independent exact Euclidean projection onto the inscribed regular `n`-gon
    /// `K = { x : n_k . x <= h }` via nearest-point search over its `n` edges.
    fn exact_ngon_projection(ax: f64, ay: f64, radius: f64, n: usize) -> (f64, f64) {
        let h = radius * (std::f64::consts::PI / (n as f64)).cos();
        let step = 2.0 * std::f64::consts::PI / (n as f64);
        let normals: Vec<(f64, f64)> = (0..n)
            .map(|k| {
                let th = (k as f64) * step;
                (th.cos(), th.sin())
            })
            .collect();
        if normals
            .iter()
            .all(|&(nx, ny)| nx * ax + ny * ay <= h + 1e-14 * radius)
        {
            return (ax, ay);
        }
        let verts: Vec<(f64, f64)> = (0..n)
            .map(|k| {
                let (n0x, n0y) = normals[k];
                let (n1x, n1y) = normals[(k + 1) % n];
                let det = n0x * n1y - n0y * n1x;
                (h * (n1y - n0y) / det, h * (n0x - n1x) / det)
            })
            .collect();
        let mut best = (0.0, 0.0);
        let mut best_d2 = f64::INFINITY;
        for k in 0..n {
            let (x0, y0) = verts[(k + n - 1) % n];
            let (x1, y1) = verts[k];
            let (dx, dy) = (x1 - x0, y1 - y0);
            let t = (((ax - x0) * dx + (ay - y0) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            let (px, py) = (x0 + t * dx, y0 + t * dy);
            let d2 = (ax - px) * (ax - px) + (ay - py) * (ay - py);
            if d2 < best_d2 {
                best_d2 = d2;
                best = (px, py);
            }
        }
        best
    }

    #[test]
    fn analytical_friction_circle_is_exact_projection_onto_16gon() {
        let mu = 0.25;
        let g = 9.80665;
        let radius = mu * g;
        let n = 16usize;
        let h = radius * (std::f64::consts::PI / (n as f64)).cos();
        let step = 2.0 * std::f64::consts::PI / (n as f64);

        let compiled = AnalyticalModuleKind::FrictionCircle {
            mu,
            gravity_mps2: g,
            facets: n,
        }
        .compile()
        .unwrap();
        assert_eq!(compiled.head.layers.len(), 4);
        assert!((compiled.max_pwl_error_bound - (radius - h)).abs() < 1e-12);
        let total_params: usize = compiled
            .head
            .layers
            .iter()
            .map(|l| l.weight.data.len() + l.bias.len())
            .sum();
        assert_eq!(total_params, 942);

        // Sweep 1,008 (ax, ay) pairs (72 angles x 14 radii up to 3 * mu * g).
        let radii = [
            0.0, 0.25, 0.5, 0.85, 0.98, 0.999, 1.0, 1.02, 1.15, 1.4, 1.8, 2.2, 2.6, 3.0,
        ];
        for deg_idx in 0..72 {
            let ang = 2.0 * std::f64::consts::PI * (deg_idx as f64) / 72.0;
            for &mult in &radii {
                let ax = mult * radius * ang.cos();
                let ay = mult * radius * ang.sin();
                let out = compiled.head.forward(&[ax, ay]).unwrap();
                let (rx, ry) = exact_ngon_projection(ax, ay, radius, n);

                // Every output lies in K and therefore has Euclidean norm <= mu * g.
                for k in 0..n {
                    let th = (k as f64) * step;
                    assert!(
                        th.cos() * out[0] + th.sin() * out[1] - h <= 1e-12 * radius,
                        "facet {k} violated at ({ax}, {ay}): {out:?}"
                    );
                }
                assert!(out[0].hypot(out[1]) <= radius + 1e-12);
                assert!(
                    (out[0] - rx).hypot(out[1] - ry) <= 1e-12 * radius.max(1.0),
                    "projection mismatch at ({ax}, {ay}): got {out:?}, expected ({rx}, {ry})"
                );
            }
        }
    }

    #[test]
    fn analytical_friction_circle_far_field_bounded() {
        let mu = 0.25;
        let g = 9.80665;
        let radius = mu * g;
        let n = 16usize;
        let h = radius * (std::f64::consts::PI / (n as f64)).cos();
        let compiled = AnalyticalModuleKind::FrictionCircle {
            mu,
            gravity_mps2: g,
            facets: n,
        }
        .compile()
        .unwrap();

        for &scale in &[1e3_f64, 1e6_f64] {
            for idx in 0..64 {
                let ang = 2.0 * std::f64::consts::PI * (idx as f64) / 64.0;
                let ax = scale * radius * ang.cos();
                let ay = scale * radius * ang.sin();
                let out = compiled.head.forward(&[ax, ay]).unwrap();
                let (rx, ry) = exact_ngon_projection(ax, ay, radius, n);
                let norm = out[0].hypot(out[1]);
                let tol = 1e-12 * scale * radius;
                assert!(
                    norm >= h - tol && norm <= radius + tol,
                    "far-field norm {norm} outside [{h}, {radius}] at scale={scale} idx={idx}"
                );
                assert!(
                    (out[0] - rx).hypot(out[1] - ry) <= tol,
                    "far-field mismatch at scale={scale} idx={idx}: got {out:?}, expected ({rx}, {ry})"
                );
            }
        }
    }

    #[test]
    fn radial_friction_circle_barrier_handles_extreme_and_invalid_inputs() {
        let mu = 0.25;
        let g = 9.80665;
        let radius = mu * g;

        let (hx, hy) = apply_friction_circle_barrier(1e200, 1e200, mu, g);
        assert!((hx.hypot(hy) - radius).abs() < 1e-12);
        assert!((hx - hy).abs() < 1e-12);

        assert_eq!(apply_friction_circle_barrier(5.0, 0.0, -0.2, g), (0.0, 0.0));
        assert_eq!(apply_friction_circle_barrier(5.0, 0.0, 0.0, g), (0.0, 0.0));
        assert_eq!(
            apply_friction_circle_barrier(f64::NAN, 1.0, mu, g),
            (0.0, 0.0)
        );
        assert_eq!(
            apply_friction_circle_barrier(f64::INFINITY, 1.0, mu, g),
            (0.0, 0.0)
        );
    }

    #[test]
    fn rank_k_leakage_505_checked_after_symmetry_projection_and_pairwise_cosine() {
        let mut tensors = BTreeMap::new();
        tensors.insert(
            "w".to_owned(),
            TensorData::from_f64(vec![1, 2], &[1.0, 1.0], TensorDtype::F64).unwrap(),
        );
        let parent = SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors,
        };

        // Asymmetric anchor bank protecting only dim 0; delta edits only dim 1 (zero leakage
        // before symmetry), then C2 swap mixes dim 1 into dim 0 (final leakage = 0.5).
        let mut bank = AnchorBank::new(2);
        bank.push_batch("asym", &[vec![1.0, 0.0]]).unwrap();
        let swap = crate::project::GroupElementAction {
            name: "swap".to_owned(),
            rho_in: Matrix::from_vec(2, 2, vec![0.0, 1.0, 1.0, 0.0]).unwrap(),
            rho_out: Matrix::identity(1),
        };
        let sym = SymmetryMode::ExactGroup(vec![
            crate::project::GroupElementAction {
                name: "id".to_owned(),
                rho_in: Matrix::identity(2),
                rho_out: Matrix::identity(1),
            },
            swap,
        ]);
        let op = SurgicalOperator::RankKCausalEdit {
            tensor: "w".to_owned(),
            u: Matrix::from_vec(1, 1, vec![1.0]).unwrap(),
            sigma: vec![1.0],
            v: Matrix::from_vec(2, 1, vec![0.0, 1.0]).unwrap(),
        };

        let tight_ctx = PatchContext {
            target_scope: EditTargetScope::ActionHead,
            kill_wsp_brick_active: false,
            anchor_bank: Some(&bank),
            tikhonov_lambda: 0.0,
            max_anchor_leakage: 0.1,
            symmetry: Some(&sym),
            dormancy_receipt: None,
            cosmetic_failure_twins: None,
            physical_safe_twins: None,
            min_cosmetic_margin: 0.05,
        };
        let err = apply_surgical_patch(&parent, &op, &tight_ctx).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-505");

        // Scaling [1, 1] by two starts at [1, 1]. The hard projector
        // leaves [0, 1], then the swap average restores a leak of 1/2.
        let steer = SurgicalOperator::NeuronSteerClamp {
            tensor: "w".to_owned(),
            neuron_indices: vec![0],
            scale_factors: vec![2.0],
        };
        assert_eq!(
            apply_surgical_patch(&parent, &steer, &tight_ctx).unwrap_err(),
            WeightsError::AnchorLeakageExceeded {
                observed: 0.5,
                required: 0.1
            }
        );

        let loose_ctx = PatchContext {
            max_anchor_leakage: 1.0,
            ..tight_ctx
        };
        let (written, wp) = apply_surgical_patch(&parent, &op, &loose_ctx).unwrap();
        let (steered, clamp) = apply_surgical_patch(&parent, &steer, &loose_ctx).unwrap();
        assert_eq!(steered, written);
        assert_eq!(clamp.tensor_deltas, wp.tensor_deltas);
        assert_eq!(clamp.max_anchor_leakage, wp.max_anchor_leakage);
        assert_ne!(clamp.patch_id, wp.patch_id);
        assert!(
            (wp.max_anchor_leakage - 0.5).abs() < 1e-12,
            "expected final post-symmetry leakage 0.5, got {}",
            wp.max_anchor_leakage
        );

        // Pairwise cosine overlap reports exact 0.2 between (1, 0) and (0.2, sqrt(0.96)).
        let no_ctx = PatchContext {
            target_scope: EditTargetScope::ActionHead,
            kill_wsp_brick_active: false,
            anchor_bank: None,
            tikhonov_lambda: 1e-3,
            max_anchor_leakage: 1.0,
            symmetry: None,
            dormancy_receipt: None,
            cosmetic_failure_twins: None,
            physical_safe_twins: None,
            min_cosmetic_margin: 0.05,
        };
        let op_a = SurgicalOperator::RankKCausalEdit {
            tensor: "w".to_owned(),
            u: Matrix::from_vec(1, 1, vec![1.0]).unwrap(),
            sigma: vec![1.0],
            v: Matrix::from_vec(2, 1, vec![1.0, 0.0]).unwrap(),
        };
        let op_b = SurgicalOperator::RankKCausalEdit {
            tensor: "w".to_owned(),
            u: Matrix::from_vec(1, 1, vec![1.0]).unwrap(),
            sigma: vec![1.0],
            v: Matrix::from_vec(2, 1, vec![0.2, 0.96_f64.sqrt()]).unwrap(),
        };
        let (_, pa) = apply_surgical_patch(&parent, &op_a, &no_ctx).unwrap();
        let (_, pb) = apply_surgical_patch(&parent, &op_b, &no_ctx).unwrap();
        let cos = max_pairwise_cosine_overlap(&[pa, pb]).unwrap();
        assert!((cos - 0.2).abs() < 1e-12, "got cos={cos}");
    }

    #[test]
    fn stopping_distance_error_bound_matches_exact_midpoint_and_rejects_duplicate_knots() {
        let dup_err = AnalyticalModuleKind::StoppingDistance {
            a_max_mps2: 8.0,
            d_min_m: 10.0,
            v_knots: vec![0.0, 5.0, 5.0, 10.0],
        }
        .compile()
        .unwrap_err();
        assert!(matches!(dup_err, WeightsError::NonFinite { .. }));

        // On [12, 15] with d_min = 10, f(v) = v^2 / 20 has midpoint error (3^2)/(8*10) = 0.1125.
        let compiled = AnalyticalModuleKind::StoppingDistance {
            a_max_mps2: 20.0,
            d_min_m: 10.0,
            v_knots: vec![0.0, 12.0, 15.0],
        }
        .compile()
        .unwrap();
        // Widest segment is [0, 12] -> 144 / 80 = 1.8.
        assert!((compiled.max_pwl_error_bound - 1.8).abs() < 1e-12);
        let mid_6 = compiled.head.forward(&[6.0]).unwrap()[0];
        let exact_6 = 36.0 / 20.0;
        let err_6 = (mid_6 - exact_6).abs();
        assert!((err_6 - 1.8).abs() < 1e-12, "got err_6={err_6}");
        assert!(err_6 <= compiled.max_pwl_error_bound + 1e-12);
    }

    #[test]
    fn compose_and_bisect_tolerate_parallel_vectors_without_ieee754_overshoot() {
        let mut tensors = BTreeMap::new();
        tensors.insert(
            "w".to_owned(),
            TensorData::from_f64(vec![1, 3], &[1.0, 1.0, 1.0], TensorDtype::F64).unwrap(),
        );
        let parent = SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors,
        };
        let ctx = PatchContext {
            target_scope: EditTargetScope::ActionHead,
            kill_wsp_brick_active: false,
            anchor_bank: None,
            tikhonov_lambda: 1e-3,
            max_anchor_leakage: 1.0,
            symmetry: None,
            dormancy_receipt: None,
            cosmetic_failure_twins: None,
            physical_safe_twins: None,
            min_cosmetic_margin: 0.05,
        };
        // [1, 1, 1] has dot / (sqrt(3)*sqrt(3)) = 1.0000000000000002 in IEEE-754 before clamping.
        let op = SurgicalOperator::RankKCausalEdit {
            tensor: "w".to_owned(),
            u: Matrix::from_vec(1, 1, vec![1.0]).unwrap(),
            sigma: vec![0.5],
            v: Matrix::from_vec(3, 1, vec![1.0, 1.0, 1.0]).unwrap(),
        };
        let (_, p1) = apply_surgical_patch(&parent, &op, &ctx).unwrap();
        let (_, p2) = apply_surgical_patch(&parent, &op, &ctx).unwrap();
        assert!(max_pairwise_cosine_overlap(&[p1.clone(), p2.clone()]).unwrap() <= 1.0);
        assert!(compose_patches(&parent, &[p1.clone(), p2.clone()], 1.0).is_ok());

        let bis = bisect_patches(&parent, &[p1, p2], |cand| {
            cand.tensors["w"].to_f64_vec().unwrap()[0] < 1.8
        })
        .unwrap();
        assert_eq!(bis.offending_index, Some(1));
        assert!(bis.excision_restores_pass);
    }

    #[test]
    fn operators_reject_duplicate_steer_neurons_and_slot_name_collisions() {
        let mut tensors = BTreeMap::new();
        tensors.insert(
            "w".to_owned(),
            TensorData::from_f64(vec![2, 2], &[1.0, 2.0, 3.0, 4.0], TensorDtype::F64).unwrap(),
        );
        let parent = SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors,
        };
        let ctx = PatchContext {
            target_scope: EditTargetScope::ActionHead,
            kill_wsp_brick_active: false,
            anchor_bank: None,
            tikhonov_lambda: 1e-3,
            max_anchor_leakage: 1.0,
            symmetry: None,
            dormancy_receipt: None,
            cosmetic_failure_twins: None,
            physical_safe_twins: None,
            min_cosmetic_margin: 0.05,
        };

        let dup_steer = SurgicalOperator::NeuronSteerClamp {
            tensor: "w".to_owned(),
            neuron_indices: vec![0, 0],
            scale_factors: vec![0.5, 0.8],
        };
        assert!(matches!(
            apply_surgical_patch(&parent, &dup_steer, &ctx),
            Err(WeightsError::ShapeMismatch { .. })
        ));

        let slot = SurgicalOperator::SafeResidualSlot {
            slot_name: "dup_slot".to_owned(),
            trigger_weights: Matrix::from_vec(1, 2, vec![1.0, 0.0]).unwrap(),
            trigger_biases: vec![-1.0],
            action_deltas: Matrix::from_vec(2, 1, vec![0.5, -0.5]).unwrap(),
        };
        let (once, _) = apply_surgical_patch(&parent, &slot, &ctx).unwrap();
        let err = apply_surgical_patch(&once, &slot, &ctx).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-506");
    }

    #[test]
    fn apply_surgical_patch_uses_dual_woodbury_for_wide_action_head() {
        let m = 4usize;
        let d = 1024usize;
        let n = 16usize;
        let mut tensors = BTreeMap::new();
        tensors.insert(
            "head.proj".to_owned(),
            TensorData::from_f64(vec![m, d], &vec![0.125; m * d], TensorDtype::F32).unwrap(),
        );
        let parent = SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors,
        };
        let mut bank = AnchorBank::new(d);
        let mut rows = Vec::with_capacity(n);
        for i in 0..n {
            let mut row = vec![0.0; d];
            row[i * 32] = 1.0;
            row[i * 32 + 1] = -0.5;
            rows.push(row);
        }
        bank.push_batch("wide_anchors", &rows).unwrap();
        let mut u_data = vec![0.0; m];
        u_data[0] = 1.0;
        let mut v_data = vec![0.0; d];
        for (idx, slot) in v_data.iter_mut().enumerate() {
            *slot = if idx % 2 == 0 { 0.05 } else { -0.025 };
        }
        let op = SurgicalOperator::RankKCausalEdit {
            tensor: "head.proj".to_owned(),
            u: Matrix::from_vec(m, 1, u_data).unwrap(),
            sigma: vec![1.0],
            v: Matrix::from_vec(d, 1, v_data).unwrap(),
        };
        let ctx = PatchContext {
            target_scope: EditTargetScope::ActionHead,
            kill_wsp_brick_active: false,
            anchor_bank: Some(&bank),
            tikhonov_lambda: 1e-4,
            max_anchor_leakage: 1e-2,
            symmetry: None,
            dormancy_receipt: None,
            cosmetic_failure_twins: None,
            physical_safe_twins: None,
            min_cosmetic_margin: 0.05,
        };
        let (_patched, wp) = apply_surgical_patch(&parent, &op, &ctx).unwrap();
        assert!(wp.max_anchor_leakage <= 1e-2);
        assert!(wp.params_modified > 0);
    }

    #[test]
    fn stack_interference_audit_detects_constructive_alignment_and_cancellation() {
        let mut tensors = BTreeMap::new();
        tensors.insert(
            "head.w".to_owned(),
            TensorData::from_f64(vec![4, 4], &[0.5; 16], TensorDtype::F32).unwrap(),
        );
        let parent = SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors,
        };
        let bare_ctx = PatchContext {
            target_scope: EditTargetScope::ActionHead,
            kill_wsp_brick_active: false,
            anchor_bank: None,
            tikhonov_lambda: 1e-3,
            max_anchor_leakage: 1.0,
            symmetry: None,
            dormancy_receipt: None,
            cosmetic_failure_twins: None,
            physical_safe_twins: None,
            min_cosmetic_margin: 0.05,
        };
        let mk_rank1 = |v: [f64; 4]| {
            let op = SurgicalOperator::RankKCausalEdit {
                tensor: "head.w".to_owned(),
                u: Matrix::from_vec(4, 1, vec![1.0, 0.0, 0.0, 0.0]).unwrap(),
                sigma: vec![0.1],
                v: Matrix::from_vec(4, 1, v.to_vec()).unwrap(),
            };
            apply_surgical_patch(&parent, &op, &bare_ctx).unwrap().1
        };

        // Three low-pairwise-cosine patches that ALL share a positive component on coordinate 0:
        // pairwise cosine = 0.25 / (0.25 + 1.0) = 0.20 (passes typical 0.25 cosine gate!),
        // yet constructively amplify on coordinate 0 (`net_cross_energy > 0`)!
        let p1 = mk_rank1([0.5, 1.0, 0.0, 0.0]);
        let p2 = mk_rank1([0.5, 0.0, 1.0, 0.0]);
        let p3 = mk_rank1([0.5, 0.0, 0.0, 1.0]);
        let mut bank = AnchorBank::new(4);
        bank.push_batch("a", &[vec![1.0, 0.0, 0.0, 0.0]]).unwrap();

        let report =
            audit_patch_stack_interference(&[p1.clone(), p2.clone(), p3.clone()], Some(&bank))
                .unwrap();
        assert_eq!(report.per_tensor.len(), 1);
        let t = &report.per_tensor[0];
        // Each nonzero row has length sqrt(.05^2 + .1^2); the sum is
        // [.15, .1, .1, .1]. These rank-one norms are independent of SVD.
        let individual = 0.05_f64.hypot(0.1);
        let combined = 0.0525_f64.sqrt();
        assert!((t.combined_spectral_norm - combined).abs() < 1e-13);
        assert!((t.spectral_alignment_ratio - combined / (3.0 * individual)).abs() < 1e-13);
        assert!((t.net_cross_energy - 0.015).abs() < 1e-13);
        for i in 0..3 {
            assert!((t.per_patch_spectral_norms[i] - individual).abs() < 1e-13);
            for j in 0..3 {
                let expected = if i == j { 0.0125 } else { 0.0025 };
                assert!((t.gram_matrix.get(i, j) - expected).abs() < 1e-13);
            }
        }
        let repeat =
            audit_patch_stack_interference(&[p1.clone(), p2.clone(), p3.clone()], Some(&bank))
                .unwrap();
        assert_eq!(report, repeat);
        assert_eq!(
            t.combined_spectral_norm.to_bits(),
            repeat.per_tensor[0].combined_spectral_norm.to_bits()
        );
        assert!(t.max_pairwise_cosine <= 0.21);
        assert!(
            t.net_cross_energy > 0.0,
            "expected constructive net_cross_energy > 0, got {}",
            t.net_cross_energy
        );
        assert!(t.combined_spectral_norm <= t.triangle_spectral_bound + 1e-12);
        // Combined spectral norm strictly exceeds each individual patch's norm due to constructive sum.
        assert!(t.combined_spectral_norm > t.per_patch_spectral_norms[0] * 1.5);
        // Certified spectral leakage bound strictly upper-bounds actual linear leakage on bank.
        let bound = report.certified_spectral_leakage_bound.unwrap();
        let mut combined_vec = vec![0.0_f64; 16];
        for patch in [&p1, &p2, &p3] {
            let delta = &patch.tensor_deltas["head.w"].2;
            for (acc, &v) in combined_vec.iter_mut().zip(delta.iter()) {
                *acc += v;
            }
        }
        let combined_mat = Matrix::from_vec(4, 4, combined_vec).unwrap();
        let actual_leak = bank.check_linear_leakage(&combined_mat, f64::MAX).unwrap();
        assert!(actual_leak <= bound + 1e-12);
        assert!(actual_leak > 0.14);

        let mut tiny = p1.clone();
        let (_, _, delta) = tiny.tensor_deltas.get_mut("head.w").unwrap();
        delta.fill(0.0);
        delta[0] = 1e-200;
        let pair = [tiny.clone(), tiny];
        let small = audit_patch_stack_interference(&pair, Some(&bank)).unwrap();
        assert_eq!(small.per_tensor[0].max_pairwise_cosine, 1.0);
        assert_eq!(
            small.per_tensor[0].max_pairwise_cosine,
            max_pairwise_cosine_overlap(&pair).unwrap()
        );
        assert_eq!(small.certified_spectral_leakage_bound, Some(2e-200));

        // Destructive cancellation: p1 + (-p1) => combined_spectral_norm ~ 0, net_cross_energy < 0!
        let p_neg = mk_rank1([-0.5, -1.0, 0.0, 0.0]);
        let cancel = audit_patch_stack_interference(&[p1, p_neg], None).unwrap();
        let tc = &cancel.per_tensor[0];
        assert!(tc.combined_spectral_norm < 1e-12);
        assert!(tc.spectral_alignment_ratio < 1e-12);
        assert!(tc.net_cross_energy < 0.0);
    }

    #[test]
    fn measured_stack_checks_reinforcement_without_rejecting_a_loose_bound() {
        let parent = SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors: [(
                "w".to_owned(),
                TensorData::from_f64(vec![1, 4], &[0.0; 4], TensorDtype::F64).unwrap(),
            )]
            .into(),
        };
        let mut bank = AnchorBank::new(4);
        bank.push_batch("shared", &[vec![1.0, 0.0, 0.0, 0.0]])
            .unwrap();
        let stack = |limit| {
            let ctx = PatchContext {
                target_scope: EditTargetScope::ActionHead,
                kill_wsp_brick_active: false,
                anchor_bank: Some(&bank),
                tikhonov_lambda: 1.0,
                max_anchor_leakage: limit,
                symmetry: None,
                dormancy_receipt: None,
                cosmetic_failure_twins: None,
                physical_safe_twins: None,
                min_cosmetic_margin: 0.05,
            };
            [1, 2, 3].map(|column| {
                let mut v = vec![0.5, 0.0, 0.0, 0.0];
                v[column] = 1.0;
                let op = SurgicalOperator::RankKCausalEdit {
                    tensor: "w".to_owned(),
                    u: Matrix::identity(1),
                    sigma: vec![0.1],
                    v: Matrix::from_vec(4, 1, v).unwrap(),
                };
                apply_surgical_patch(&parent, &op, &ctx).unwrap().1
            })
        };
        let strict = stack(0.05);
        assert!(max_pairwise_cosine_overlap(&strict).unwrap() < 0.25);
        assert!(matches!(
            compose_patches_with_bank(&parent, &strict, 0.25, Some(&bank)),
            Err(WeightsError::AnchorConflict { index: 2, observed, required })
            if (observed - 0.075).abs() < 1e-13 && required == 0.05
        ));
        let allowed = stack(0.08);
        let audit = audit_patch_stack_interference(&allowed, Some(&bank)).unwrap();
        assert!(audit.certified_spectral_leakage_bound.unwrap() > 0.08);
        let (written, summary) =
            compose_patches_with_bank(&parent, &allowed, 0.25, Some(&bank)).unwrap();
        assert!((summary.max_anchor_leakage - 0.075).abs() < 1e-13);
        assert!((written.tensors["w"].to_f64_vec().unwrap()[0] - 0.075).abs() < 1e-13);
    }

    #[test]
    fn delta_spectral_norm_rejects_non_finite_entries_instead_of_returning_zero() {
        let nan_mat = Matrix {
            rows: 1,
            cols: 2,
            data: vec![f64::NAN, f64::NAN],
        };
        assert!(matches!(
            delta_spectral_norm(nan_mat),
            Err(WeightsError::NonFinite { .. })
        ));
        let inf_mat = Matrix {
            rows: 1,
            cols: 2,
            data: vec![f64::INFINITY, 0.0],
        };
        assert!(matches!(
            delta_spectral_norm(inf_mat),
            Err(WeightsError::NonFinite { .. })
        ));
    }

    #[test]
    fn dormant_neuron_inject_rejects_aliased_tensor_in_and_tensor_out() {
        use std::collections::BTreeMap;

        use crate::xray::scan_stratified_dormancy;

        let mut tensors = BTreeMap::new();
        tensors.insert(
            "layer.w".to_owned(),
            TensorData::from_f64(vec![2, 2], &[1.0, 0.0, 0.0, 1.0], TensorDtype::F64).unwrap(),
        );
        let parent = SafeTensorsArchive {
            tensors,
            metadata: BTreeMap::new(),
        };
        let mut strata = BTreeMap::new();
        strata.insert("dry".to_owned(), vec![vec![0.0, 0.5]]);
        strata.insert("wet".to_owned(), vec![vec![0.0, 0.7]]);
        let receipt =
            scan_stratified_dormancy(parent.compute_weight_id(), "layer.w", &strata, 1e-4)
                .expect("receipt");
        let op = SurgicalOperator::DormantNeuronInject {
            tensor_in: "layer.w".to_owned(),
            tensor_out: "layer.w".to_owned(),
            neuron_indices: vec![0],
            trigger_weights: vec![vec![0.2, 0.3]],
            trigger_biases: vec![-0.1],
            action_deltas: vec![vec![0.4, 0.5]],
        };
        let ctx = PatchContext {
            target_scope: EditTargetScope::ActionHead,
            kill_wsp_brick_active: false,
            anchor_bank: None,
            tikhonov_lambda: 1e-4,
            max_anchor_leakage: 1e-3,
            symmetry: None,
            dormancy_receipt: Some(&receipt),
            cosmetic_failure_twins: None,
            physical_safe_twins: None,
            min_cosmetic_margin: 0.05,
        };
        assert!(matches!(
            apply_surgical_patch(&parent, &op, &ctx),
            Err(WeightsError::ShapeMismatch { .. })
        ));
    }

    #[test]
    fn operators_reject_compile_overflow_excessive_facets_and_margin_overflow() {
        assert!(matches!(
            AnalyticalModuleKind::TorqueThermalBarrier {
                t_warn: 0.0,
                t_max: 1e-308,
                tau_max: 1e20,
            }
            .compile(),
            Err(WeightsError::NonFinite { .. })
        ));
        assert!(matches!(
            AnalyticalModuleKind::AckermannSteerRate {
                wheelbase_m: 2.5,
                delta_max_rad: 0.5,
                rate_max_rad_s: 1e200,
                dt_s: 1e200,
            }
            .compile(),
            Err(WeightsError::NonFinite { .. })
        ));
        assert!(matches!(
            AnalyticalModuleKind::FrictionCircle {
                mu: 0.8,
                gravity_mps2: 9.81,
                facets: 100_000,
            }
            .compile(),
            Err(WeightsError::ShapeMismatch { .. })
        ));

        // Margin overflow (`dot - (-1e308) -> +Inf`) must fail closed instead of passing `> min_margin`.
        assert!(matches!(
            check_cosmetic_twin_invariance(&[1.0], -1e308, &[vec![1e308]], &[], 0.1),
            Err(WeightsError::NonFinite { .. })
        ));
        // Safe-twin activation underflow (`dot - 1e308 -> -Inf`) must fail closed instead of passing `<= 0`.
        assert!(matches!(
            check_cosmetic_twin_invariance(&[1.0], 1e308, &[vec![1e308]], &[vec![-1e308]], -1.0),
            Err(WeightsError::NonFinite { .. })
        ));
    }
}
