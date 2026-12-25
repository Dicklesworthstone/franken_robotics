//! Current conventions (`dc`, `phase-peak`, `phase-rms`, `q-axis`) and normalization to
//! power-invariant `dq` coordinates (`ADR-SINEW-05`, `N15a-02`, `RCB-07A`).
//! Strictly typed via `frob_core::qty` (Rule L-6).

use frob_core::qty::{Angle, Current, Power, Resistance};

/// Authored motor current rating convention (`ADR-SINEW-05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CurrentConvention {
    /// Direct-current equivalent current.
    Dc,
    /// Sinusoidal 3-phase line peak amplitude `I_peak`.
    PhasePeak,
    /// Sinusoidal 3-phase RMS current `I_rms = I_peak / sqrt(2)`.
    PhaseRms,
    /// Power-invariant Park-Clarke `q`-axis current `I_q_pi = sqrt(3/2) * I_peak`.
    PowerInvariantQAxis,
}

/// Power-invariant `(i_d, i_q)` stator current coordinates where instantaneous copper loss is
/// `P_cu = R_phase * (i_d^2 + i_q^2)` identically to 3-phase `R_phase * (i_a^2 + i_b^2 + i_c^2)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PowerInvariantDqCurrent {
    pub i_d: Current,
    pub i_q: Current,
}

impl PowerInvariantDqCurrent {
    /// Exact Clarke-Park power-invariant transformation from balanced 3-phase currents `(i_a, i_b, i_c)`
    /// at electrical rotor angle `theta_elec`.
    #[must_use]
    pub fn from_three_phase(i_a: Current, i_b: Current, i_c: Current, theta_elec: Angle) -> Self {
        let sqrt_two_thirds = core::f64::consts::SQRT_2 / 3.0_f64.sqrt();
        let inv_sqrt_2 = core::f64::consts::FRAC_1_SQRT_2;
        let a = i_a.value();
        let b = i_b.value();
        let c = i_c.value();
        // Power-invariant alpha-beta (zero-sequence discarded for balanced Y-winding)
        let alpha = sqrt_two_thirds * (a - 0.5 * b - 0.5 * c);
        let beta = inv_sqrt_2 * (b - c);
        let ct = theta_elec.value().cos();
        let st = theta_elec.value().sin();
        Self {
            i_d: Current::new(ct * alpha + st * beta),
            i_q: Current::new(-st * alpha + ct * beta),
        }
    }

    /// Ohmic copper dissipation `R_phase * (i_d^2 + i_q^2)` (invariant under Clarke-Park!).
    #[must_use]
    pub fn copper_loss(self, phase_resistance: Resistance) -> Power {
        let r = phase_resistance.value();
        if !r.is_finite() || r < 0.0 {
            return Power::new(f64::NAN);
        }
        let id = self.i_d.value();
        let iq = self.i_q.value();
        Power::new(r * (id * id + iq * iq))
    }
}

/// Convert a scalar current limit from any [`CurrentConvention`] into power-invariant `q`-axis current.
#[must_use]
pub fn normalize_to_power_invariant_iq(current: Current, convention: CurrentConvention) -> Current {
    let v = current.value();
    let scaled = match convention {
        CurrentConvention::Dc | CurrentConvention::PowerInvariantQAxis => v,
        CurrentConvention::PhasePeak => v * (3.0_f64.sqrt() / core::f64::consts::SQRT_2),
        CurrentConvention::PhaseRms => v * 3.0_f64.sqrt(),
    };
    Current::new(scaled)
}
