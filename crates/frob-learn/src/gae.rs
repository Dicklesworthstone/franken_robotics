//! Deterministic Generalized Advantage Estimation (GAE) over rollout buffers (`RCB-08`).

use std::fmt;

use crate::rollout::RolloutBuffer;

/// GAE hyperparameters (`gamma` discount, `lambda` trace decay).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GaeConfig {
    pub gamma: f64,
    pub lambda: f64,
    pub bootstrap_value: f64,
}

impl Default for GaeConfig {
    fn default() -> Self {
        Self {
            gamma: 0.99,
            lambda: 0.95,
            bootstrap_value: 0.0,
        }
    }
}

/// Errors returned by GAE computation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GaeError {
    InvalidHyperparameter(&'static str),
    NonFiniteTrajectory,
}

impl fmt::Display for GaeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidHyperparameter(msg) => write!(f, "invalid GAE hyperparameter: {msg}"),
            Self::NonFiniteTrajectory => {
                f.write_str("non-finite reward or value in rollout trajectory")
            }
        }
    }
}

impl std::error::Error for GaeError {}

/// Reverse-time GAE decomposition of a rollout buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct GaeTrajectory {
    pub td_errors: Vec<f64>,
    pub advantages: Vec<f64>,
    pub normalized_advantages: Vec<f64>,
    pub returns: Vec<f64>,
}

/// Compute exact deterministic GAE advantages and returns over `buffer`.
pub fn compute_gae(buffer: &RolloutBuffer, cfg: GaeConfig) -> Result<GaeTrajectory, GaeError> {
    if !cfg.gamma.is_finite() || !(0.0..=1.0).contains(&cfg.gamma) {
        return Err(GaeError::InvalidHyperparameter("gamma must be in [0, 1]"));
    }
    if !cfg.lambda.is_finite() || !(0.0..=1.0).contains(&cfg.lambda) {
        return Err(GaeError::InvalidHyperparameter("lambda must be in [0, 1]"));
    }
    if !cfg.bootstrap_value.is_finite() {
        return Err(GaeError::InvalidHyperparameter(
            "bootstrap_value must be finite",
        ));
    }

    let transitions = buffer.transitions();
    let n = transitions.len();
    if n == 0 {
        return Ok(GaeTrajectory {
            td_errors: Vec::new(),
            advantages: Vec::new(),
            normalized_advantages: Vec::new(),
            returns: Vec::new(),
        });
    }

    let mut td_errors = vec![0.0; n];
    let mut advantages = vec![0.0; n];
    let mut returns = vec![0.0; n];
    let mut running_gae = 0.0;

    for t in (0..n).rev() {
        let tr = &transitions[t];
        if !tr.reward.is_finite() || !tr.value_estimate.is_finite() {
            return Err(GaeError::NonFiniteTrajectory);
        }
        let non_terminal = if tr.done { 0.0 } else { 1.0 };
        let next_v = if t + 1 < n {
            transitions[t + 1].value_estimate
        } else {
            cfg.bootstrap_value
        };
        let delta = tr.reward + cfg.gamma * next_v * non_terminal - tr.value_estimate;
        running_gae = delta + cfg.gamma * cfg.lambda * non_terminal * running_gae;
        let ret = running_gae + tr.value_estimate;
        if !delta.is_finite() || !running_gae.is_finite() || !ret.is_finite() {
            return Err(GaeError::NonFiniteTrajectory);
        }
        td_errors[t] = delta;
        advantages[t] = running_gae;
        returns[t] = ret;
    }

    let n_f = n as f64;
    let mean: f64 = advantages.iter().map(|&a| a / n_f).sum();
    if !mean.is_finite() {
        return Err(GaeError::NonFiniteTrajectory);
    }
    // Scale-invariant half-shifted deviations avoid overflow in `(a - mean)^2` at extreme finite scales.
    let max_half = advantages
        .iter()
        .map(|&a| (0.5 * a - 0.5 * mean).abs())
        .fold(0.0_f64, f64::max);
    let normalized_advantages = if max_half > 0.0 {
        let scaled_var: f64 = advantages
            .iter()
            .map(|&a| {
                let d = (0.5 * a - 0.5 * mean) / max_half;
                d * d
            })
            .sum::<f64>()
            / n_f;
        let rms = scaled_var.sqrt();
        let std = 2.0 * max_half * rms;
        if !rms.is_finite() || rms == 0.0 {
            return Err(GaeError::NonFiniteTrajectory);
        }
        if std > 1e-12 {
            advantages
                .iter()
                .map(|&a| ((0.5 * a - 0.5 * mean) / max_half) / rms)
                .collect()
        } else {
            vec![0.0; n]
        }
    } else {
        vec![0.0; n]
    };

    Ok(GaeTrajectory {
        td_errors,
        advantages,
        normalized_advantages,
        returns,
    })
}
