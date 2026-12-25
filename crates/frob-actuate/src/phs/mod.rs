//! Port-Hamiltonian referee elements: winding inductor, gyrator, rotor inertia, and
//! structural passivity checks (`PO-SINEW-01`, `PO-SINEW-03`, `N15a-05`, `N15a-06`, `RCB-07A`).
//! Strictly typed via `frob_core::qty` (Rule L-6).

use frob_core::qty::{
    AngularVelocity, Current, Energy, Inductance, MomentOfInertia, Power, Resistance, Time, Torque,
    TorqueConstant, Voltage,
};

/// State of a coupled electromechanical port-Hamiltonian motor element `(i_q, omega_r)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotorPhsState {
    pub current: Current,
    pub rotor_speed: AngularVelocity,
}

/// Parameters of a linear port-Hamiltonian PMSM/BLDC motor element (`PO-SINEW-01`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotorPhsElement {
    pub inductance: Inductance,
    pub resistance: Resistance,
    pub torque_constant: TorqueConstant,
    pub rotor_inertia: MomentOfInertia,
}

/// One stepped transition of the port-Hamiltonian motor with exact Hamiltonian storage delta
/// and non-negative resistive dissipation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhsStepReport {
    pub next_state: MotorPhsState,
    pub stored_energy_before: Energy,
    pub stored_energy_after: Energy,
    pub electrical_in_power: Power,
    pub shaft_out_power: Power,
    pub resistive_dissipation: Power,
    pub power_balance_residual: Power,
    pub structurally_passive: bool,
}

impl MotorPhsElement {
    /// Total Hamiltonian stored energy `H = 0.5 * L * i^2 + 0.5 * J * omega^2`.
    #[must_use]
    pub fn hamiltonian_energy(&self, state: MotorPhsState) -> Energy {
        let l = self.inductance.value();
        let j = self.rotor_inertia.value();
        let i = state.current.value();
        let w = state.rotor_speed.value();
        if !l.is_finite()
            || l < 0.0
            || !j.is_finite()
            || j < 0.0
            || !i.is_finite()
            || !w.is_finite()
        {
            return Energy::new(f64::NAN);
        }
        let h_mag = 0.5 * l * i * i;
        let h_kin = 0.5 * j * w * w;
        Energy::new(h_mag + h_kin)
    }

    /// Structural passivity check (`PO-SINEW-01`): finite `L > 0`, `R >= 0`, `J > 0`, finite `Kt`.
    #[must_use]
    pub fn is_structurally_passive(&self) -> bool {
        let l = self.inductance.value();
        let r = self.resistance.value();
        let j = self.rotor_inertia.value();
        l.is_finite()
            && l > 0.0
            && r.is_finite()
            && r >= 0.0
            && j.is_finite()
            && j > 0.0
            && self.torque_constant.value().is_finite()
    }

    /// Energy-preserving implicit-midpoint (Gauss-Legendre 1-stage) port-Hamiltonian step under
    /// terminal voltage `v_in` and external shaft load torque `tau_load` (`dt > 0`).
    ///
    /// Because the gyrator `J = [[0, -Kt], [Kt, 0]]` is skew-symmetric and `H` is quadratic,
    /// the implicit midpoint rule satisfies discrete energy conservation
    /// `(H_{k+1} - H_k) / dt == v_in * i_mid - tau_load * w_mid - R * i_mid^2`
    /// to machine precision (`< 1e-12`)!
    #[must_use]
    pub fn step_implicit_midpoint(
        &self,
        state: MotorPhsState,
        v_in: Voltage,
        tau_load: Torque,
        dt: Time,
    ) -> PhsStepReport {
        let h0 = self.hamiltonian_energy(state);
        let raw_dt = dt.value();
        let raw_l = self.inductance.value();
        let raw_r = self.resistance.value();
        let kt = self.torque_constant.value();
        let raw_j = self.rotor_inertia.value();
        let raw_v = v_in.value();
        let raw_tau = tau_load.value();
        let raw_i0 = state.current.value();
        let raw_w0 = state.rotor_speed.value();
        let valid = raw_dt.is_finite()
            && raw_dt > 0.0
            && raw_l.is_finite()
            && raw_l > 0.0
            && raw_r.is_finite()
            && raw_r >= 0.0
            && kt.is_finite()
            && raw_j.is_finite()
            && raw_j > 0.0
            && raw_v.is_finite()
            && raw_tau.is_finite()
            && raw_i0.is_finite()
            && raw_w0.is_finite();
        if !valid {
            return PhsStepReport {
                next_state: MotorPhsState {
                    current: Current::new(f64::NAN),
                    rotor_speed: AngularVelocity::new(f64::NAN),
                },
                stored_energy_before: h0,
                stored_energy_after: Energy::new(f64::NAN),
                electrical_in_power: Power::new(f64::NAN),
                shaft_out_power: Power::new(f64::NAN),
                resistive_dissipation: Power::new(f64::NAN),
                power_balance_residual: Power::new(f64::NAN),
                structurally_passive: false,
            };
        }

        let min_dt = 2.0_f64.powi(-30);
        let min_eps = 2.0_f64.powi(-40);
        let dt_s = raw_dt.max(min_dt);
        let l = raw_l.max(min_eps);
        let r = raw_r.max(0.0);
        let j = raw_j.max(min_eps);

        // Solve 2x2 linear system for midpoint state (i_m, w_m):
        // (2*L/dt + R) * i_m + Kt * w_m = v_in + (2*L/dt) * i_0
        // -Kt * i_m + (2*J/dt) * w_m    = -tau_load + (2*J/dt) * w_0
        let a11 = 2.0 * l / dt_s + r;
        let a12 = kt;
        let a21 = -kt;
        let a22 = 2.0 * j / dt_s;
        let rhs1 = raw_v + (2.0 * l / dt_s) * raw_i0;
        let rhs2 = -raw_tau + (2.0 * j / dt_s) * raw_w0;
        let det = a11 * a22 - a12 * a21;

        let i_mid = (a22 * rhs1 - a12 * rhs2) / det;
        let w_mid = (-a21 * rhs1 + a11 * rhs2) / det;
        let next = MotorPhsState {
            current: Current::new(2.0 * i_mid - raw_i0),
            rotor_speed: AngularVelocity::new(2.0 * w_mid - raw_w0),
        };
        let h1 = self.hamiltonian_energy(next);
        let p_elec = raw_v * i_mid;
        let p_shaft = raw_tau * w_mid;
        let p_diss = r * i_mid * i_mid;
        let dh_dt = (h1.value() - h0.value()) / dt_s;
        let residual = dh_dt - (p_elec - p_shaft - p_diss);

        PhsStepReport {
            next_state: next,
            stored_energy_before: h0,
            stored_energy_after: h1,
            electrical_in_power: Power::new(p_elec),
            shaft_out_power: Power::new(p_shaft),
            resistive_dissipation: Power::new(p_diss),
            power_balance_residual: Power::new(residual),
            structurally_passive: self.is_structurally_passive()
                && p_diss.is_finite()
                && residual.is_finite()
                && p_diss >= -min_eps,
        }
    }
}
