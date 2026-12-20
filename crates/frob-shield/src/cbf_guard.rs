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

    /// True iff parameters are finite, `alpha in (0, 1]`, the discrete CBF condition holds,
    /// and the resulting CBF margin `h_predicted - required_next_margin()` is finite.
    #[must_use]
    pub fn is_safe(&self) -> bool {
        let required = self.required_next_margin();
        let margin = self.h_predicted - required;
        self.h_current.is_finite()
            && self.h_predicted.is_finite()
            && self.alpha.is_finite()
            && self.alpha > 0.0
            && self.alpha <= 1.0
            && required.is_finite()
            && margin.is_finite()
            && self.h_predicted >= 0.0
            && self.h_predicted >= required - 1e-12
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

            if target_action_basis.len() != cols
                || target_action_basis.iter().any(|t| !t.value().is_finite())
            {
                return safe_stop(
                    format!(
                        "cbf-safe-stop-fallback: target_action_basis length {} != transport cols {cols} or non-finite",
                        target_action_basis.len()
                    ),
                    iterations,
                    marginal_error,
                );
            }

            // Compute blended scalar morph weight from column marginals of transport plan P.
            let mut blended_scalar = 0.0;
            for (j, basis_torque) in target_action_basis.iter().enumerate() {
                let mut col_mass = 0.0;
                for i in 0..rows {
                    col_mass += plan[i * cols + j];
                }
                blended_scalar += col_mass * basis_torque.value();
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

/// Fast-path `< 30 ns/tick` SOS/CBF + DRO safety decision (`RCB-15`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SosCbfTickAction {
    /// Nominal proposed control satisfies `dB/dt + gamma * B_dro >= 0`.
    Nominal { torque_nm: f64, barrier_value: f64 },
    /// Single-constraint closed-form CBF-QP projection enforcing forward invariance.
    CbfProjected { torque_nm: f64, barrier_value: f64 },
    /// Deterministic conservative fallback (`static-clamp-fallback`) triggered whenever `B_dro < 0`.
    StaticClampFallback {
        mode: &'static str,
        torque_nm: f64,
        barrier_value: f64,
    },
}

/// Evaluate runtime `O(d^2)` SOS barrier `B(z) = z^T Q z`, apply per-episode Wasserstein DRO
/// tightening, and project nominal torque `u_nom` via closed-form 1-constraint CBF-QP
/// `L_f B + L_g B * u + gamma * B_dro >= 0` (`RCB-15`).
///
/// Whenever `B_dro < 0.0` or `L_g B` is degenerate under violation, deterministically fails closed
/// to `SosCbfTickAction::StaticClampFallback { mode: "static-clamp-fallback", .. }`.
#[inline]
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn evaluate_sos_cbf_tick(
    runtime: &crate::sos_synth::SosBarrierRuntime,
    dro: &crate::sos_synth::WassersteinDroBudget,
    basis_z: &[f64],
    grad_norm: f64,
    lf_b: f64,
    lg_b: f64,
    u_nom: f64,
    safe_clamp_abs: f64,
) -> SosCbfTickAction {
    if basis_z.len() != runtime.dim
        || basis_z.iter().any(|v| !v.is_finite())
        || !runtime.gamma.is_finite()
        || runtime.gamma < 0.0
    {
        return SosCbfTickAction::StaticClampFallback {
            mode: "static-clamp-fallback",
            torque_nm: 0.0,
            barrier_value: f64::NEG_INFINITY,
        };
    }

    let b_nom = runtime.eval_quadratic(basis_z);
    let b_dro = dro.tightened_barrier(b_nom, grad_norm);

    if !b_dro.is_finite()
        || b_dro < 0.0
        || !lf_b.is_finite()
        || !lg_b.is_finite()
        || !u_nom.is_finite()
        || !safe_clamp_abs.is_finite()
        || safe_clamp_abs < 0.0
    {
        return SosCbfTickAction::StaticClampFallback {
            mode: "static-clamp-fallback",
            torque_nm: 0.0,
            barrier_value: b_dro,
        };
    }

    let clamp = safe_clamp_abs;
    let u_nom_clamped = u_nom.clamp(-clamp, clamp);
    let lhs_clamped = lf_b + lg_b * u_nom_clamped + runtime.gamma * b_dro;
    if lhs_clamped.is_finite() && lhs_clamped >= 0.0 {
        return SosCbfTickAction::Nominal {
            torque_nm: u_nom_clamped,
            barrier_value: b_dro,
        };
    }

    // Closed-form 1D minimum-norm CBF-QP projection onto `L_f B + L_g B * u + gamma * B_dro >= 0`:
    // solve boundary `u* = -(L_f B + gamma * B_dro) / L_g B` directly to avoid catastrophic
    // cancellation when `|u_nom| >> clamp` and squaring overflow on huge `|L_g B|`.
    let rhs = lf_b + runtime.gamma * b_dro;
    if !rhs.is_finite() || lg_b.abs() <= 1e-9 {
        return SosCbfTickAction::StaticClampFallback {
            mode: "static-clamp-fallback",
            torque_nm: 0.0,
            barrier_value: b_dro,
        };
    }
    let u_proj = (-rhs / lg_b).clamp(-clamp, clamp);
    let proj_margin = lf_b + lg_b * u_proj + runtime.gamma * b_dro;
    if !u_proj.is_finite() || !proj_margin.is_finite() || proj_margin < -1e-12 {
        return SosCbfTickAction::StaticClampFallback {
            mode: "static-clamp-fallback",
            torque_nm: 0.0,
            barrier_value: b_dro,
        };
    }
    SosCbfTickAction::CbfProjected {
        torque_nm: u_proj,
        barrier_value: b_dro,
    }
}
