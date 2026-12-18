//! Galois-Connection Actuator Safety Shield projecting `Proposed<TorqueCmd>` through
//! `frob-actuate` motor/thermal limits into sealed `Checked<TorqueCmd>` (`RCB-07C`).

use frob_actuate::envelope::MotorEnvelope;
use frob_core::m1_contracts::{ActuatorEnvelopeView, Checked, Proposed, ShieldGate, TorqueCmd};
use frob_core::qty::{AngularVelocity, Ratio};
use frob_core::refusal::Refusal;

/// Actuator-backed Galois safety shield wrapping `frob_core::m1_contracts::ShieldGate`.
#[derive(Debug, Clone)]
pub struct GaloisActuatorShield {
    joint_names: Vec<String>,
    motors: Vec<MotorEnvelope>,
}

impl GaloisActuatorShield {
    /// Construct a shield from one `MotorEnvelope` per actuated joint.
    #[must_use]
    pub fn new(joint_names: Vec<String>, motors: Vec<MotorEnvelope>) -> Self {
        Self {
            joint_names,
            motors,
        }
    }

    /// Evaluate instantaneous Galois torque ceiling at current joint speeds `omega_rad_s` and
    /// thermal derating multipliers `thermal_derate` (`[0, 1]`), then certify `Proposed<TorqueCmd>`
    /// strictly into a sealed `Checked<TorqueCmd>`.
    #[allow(clippy::result_large_err)]
    pub fn certify(
        &self,
        proposed: Proposed<TorqueCmd>,
        omega_rad_s: &[f64],
        thermal_derate: &[f64],
    ) -> Result<Checked<TorqueCmd>, Refusal> {
        let n = self.motors.len();
        let mut views = Vec::with_capacity(n);
        for i in 0..n {
            // Fail closed to 0.0 N*m if speed or thermal telemetry is missing or non-finite,
            // never assuming zero speed or full (1.0) thermal headroom on a safety shield.
            let t_cap_nm = match (omega_rad_s.get(i).copied(), thermal_derate.get(i).copied()) {
                (Some(omega), Some(derate)) if omega.is_finite() && derate.is_finite() => {
                    let cap = self.motors[i]
                        .max_torque_at_speed(
                            AngularVelocity::new(omega),
                            Ratio::new(derate.clamp(0.0, 1.0)),
                        )
                        .value();
                    if cap.is_finite() && cap > 0.0 {
                        cap
                    } else {
                        0.0
                    }
                }
                _ => 0.0,
            };
            let raw_power =
                self.motors[i].max_bus_voltage.value() * self.motors[i].max_phase_current.value();
            let power_max_w = if raw_power.is_finite() && raw_power >= 0.0 {
                raw_power
            } else {
                0.0
            };
            let name = self
                .joint_names
                .get(i)
                .cloned()
                .unwrap_or_else(|| format!("joint_{i}"));
            views.push(ActuatorEnvelopeView {
                joint_name: name,
                torque_max_nm: t_cap_nm,
                velocity_max_rad_s: 100.0,
                power_max_w,
                temp_limit_c: 120.0,
            });
        }
        let gate = ShieldGate::new(views);
        gate.certify_torques(proposed)
    }
}
