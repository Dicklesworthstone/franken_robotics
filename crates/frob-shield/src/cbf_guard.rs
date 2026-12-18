//! Discrete-time Control Barrier Function (CBF) runtime supervisor wrapping
//! `frob_control::log_sinkhorn_morph` and `frob_control::GaloisActuatorShield` (`RCB-19`, `RCB-09`).

use frob_actuate::envelope::MotorEnvelope;
use frob_control::{GaloisActuatorShield, MorphOutcome, MorphPolicyConfig, log_sinkhorn_morph};
use frob_core::auth::NoAuthorization;
use frob_core::m1_contracts::{Checked, Proposed, TorqueCmd};
use frob_core::qty::{AngularVelocity, Ratio, Torque};
use frob_core::refusal::Refusal;

/// Discrete-time CBF state and class-K decay parameter `alpha in (0, 1]`.
///
/// Safety requires `h_predicted >= (1.0 - alpha) * h_current` and `h_predicted >= 0.0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CbfBarrierState {
    pub h_current: f64,
    pub h_predicted: f64,
    pub alpha: f64,
}

impl CbfBarrierState {
    /// Required lower bound `(1.0 - alpha) * h_current` for discrete-time forward invariance.
    #[must_use]
    pub fn required_next_margin(&self) -> f64 {
        (1.0 - self.alpha) * self.h_current
    }

    /// True iff parameters are finite, `alpha in (0, 1]`, and the discrete CBF condition holds.
    #[must_use]
    pub fn is_safe(&self) -> bool {
        self.h_current.is_finite()
            && self.h_predicted.is_finite()
            && self.alpha.is_finite()
            && self.alpha > 0.0
            && self.alpha <= 1.0
            && self.h_predicted >= 0.0
            && self.h_predicted >= self.required_next_margin() - 1e-12
    }
}

/// Runtime decision emitted by the Layer-5 CBF supervisor.
#[derive(Debug, Clone, PartialEq)]
pub enum ShieldedMorphDecision {
    /// Sinkhorn morph converged, CBF invariant held, and Galois actuator shield certified output.
    CertifiedMorph {
        iterations: usize,
        marginal_error: f64,
        cbf_margin: f64,
        dual_f: Vec<f64>,
        dual_g: Vec<f64>,
    },
    /// Fail-closed safe stop (`cbf-safe-stop-fallback`) with certified zero torques.
    SafeStopFallback {
        reason: String,
        iterations: usize,
        marginal_error: f64,
    },
}

/// Complete supervised morph report carrying sealed `Checked<TorqueCmd>` and static `NoAuthorization`.
#[derive(Debug, Clone, PartialEq)]
pub struct ShieldedMorphReport {
    pub decision: ShieldedMorphDecision,
    pub checked_cmd: Checked<TorqueCmd>,
    pub authorization: NoAuthorization,
    pub reality_line: &'static str,
}

impl ShieldedMorphReport {
    /// Serialize the static `NoAuthorization` block to canonical JSON.
    #[must_use]
    pub fn authorization_json(&self) -> String {
        self.authorization.to_json()
    }
}

/// Execute log-domain Sinkhorn policy morphing, blend target-basis torques, enforce the
/// discrete-time CBF invariant, and seal the resulting command through `GaloisActuatorShield`.
///
/// Any Sinkhorn budget exhaustion (e.g., `K = 1` negative control) or CBF violation fails
/// closed into `ShieldedMorphDecision::SafeStopFallback` with certified zero torques.
#[allow(clippy::too_many_arguments, clippy::result_large_err)]
pub fn morph_and_guard_policy(
    source_dist: &[f64],
    target_dist: &[f64],
    cost_matrix: &[f64],
    morph_cfg: MorphPolicyConfig,
    warm_start: Option<(&[f64], &[f64])>,
    target_action_basis: &[Torque],
    cbf: CbfBarrierState,
    motors: &[MotorEnvelope],
    joint_names: &[String],
    omega: &[AngularVelocity],
    thermal_derate: &[Ratio],
    tick: u64,
) -> Result<ShieldedMorphReport, Refusal> {
    let shield = GaloisActuatorShield::new(joint_names.to_vec(), motors.to_vec());
    let omega_raw: Vec<f64> = omega.iter().map(|w| w.value()).collect();
    let derate_raw: Vec<f64> = thermal_derate.iter().map(|d| d.value()).collect();
    let n_joints = motors.len();

    let safe_stop = |reason: String,
                     iterations: usize,
                     marginal_error: f64|
     -> Result<ShieldedMorphReport, Refusal> {
        let zero_proposed = Proposed::new(TorqueCmd {
            torques_nm: vec![0.0; n_joints],
            tick,
        });
        let checked_cmd = shield.certify(zero_proposed, &omega_raw, &derate_raw)?;
        Ok(ShieldedMorphReport {
            decision: ShieldedMorphDecision::SafeStopFallback {
                reason,
                iterations,
                marginal_error,
            },
            checked_cmd,
            authorization: NoAuthorization::VALUE,
            reality_line: "reality: no-claim",
        })
    };

    match log_sinkhorn_morph(source_dist, target_dist, cost_matrix, morph_cfg, warm_start) {
        MorphOutcome::CbfSafeStopFallback {
            reason,
            iterations,
            marginal_error,
        } => safe_stop(reason, iterations, marginal_error),
        MorphOutcome::Converged {
            plan,
            rows,
            cols,
            iterations,
            marginal_error,
            dual_f,
            dual_g,
        } => {
            if !cbf.is_safe() {
                return safe_stop(
                    format!(
                        "cbf-safe-stop-fallback: barrier violated (h_next={:.4} < required {:.4})",
                        cbf.h_predicted,
                        cbf.required_next_margin()
                    ),
                    iterations,
                    marginal_error,
                );
            }

            // Compute blended scalar morph weight from column marginals of transport plan P.
            let mut blended_scalar = 0.0;
            for j in 0..cols {
                let mut col_mass = 0.0;
                for i in 0..rows {
                    col_mass += plan[i * cols + j];
                }
                let basis = target_action_basis.get(j).map_or(0.0, |t| t.value());
                blended_scalar += col_mass * basis;
            }

            if !blended_scalar.is_finite() {
                return safe_stop(
                    "cbf-safe-stop-fallback: non-finite blended action".to_owned(),
                    iterations,
                    marginal_error,
                );
            }

            let proposed = Proposed::new(TorqueCmd {
                torques_nm: vec![blended_scalar; n_joints],
                tick,
            });
            let checked_cmd = shield.certify(proposed, &omega_raw, &derate_raw)?;
            Ok(ShieldedMorphReport {
                decision: ShieldedMorphDecision::CertifiedMorph {
                    iterations,
                    marginal_error,
                    cbf_margin: cbf.h_predicted - cbf.required_next_margin(),
                    dual_f,
                    dual_g,
                },
                checked_cmd,
                authorization: NoAuthorization::VALUE,
                reality_line: "reality: no-claim",
            })
        }
    }
}
