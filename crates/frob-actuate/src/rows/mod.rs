//! Joint solve row descriptors for stiction, backlash, frozen bounds, and reflected rotor
//! elimination (`ADR-SINEW-02`, `ADR-SINEW-03`, `INV-SINEW-05`, `N15a-08/09/17`, `RCB-07A`).
//! Strictly typed via `frob_core::qty` (Rule L-6).

use frob_core::qty::{Angle, AngularVelocity, MomentOfInertia, Ratio, Torque};

/// Reflected rotor inertia seen at the output joint shaft: `J_reflected = J_rotor * N^2`.
#[must_use]
pub fn reflected_rotor_inertia(
    rotor_inertia: MomentOfInertia,
    gear_ratio: Ratio,
) -> MomentOfInertia {
    let j = rotor_inertia.value();
    let n = gear_ratio.value();
    if !j.is_finite() || j < 0.0 || !n.is_finite() {
        return MomentOfInertia::new(f64::NAN);
    }
    MomentOfInertia::new(j * n * n)
}

/// Active-set bilateral torque bound row emitted to the joint dynamics solver (`ADR-SINEW-03`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JointTorqueBoundRow {
    pub joint_index: usize,
    pub lower_torque: Torque,
    pub upper_torque: Torque,
    pub reflected_inertia: MomentOfInertia,
}

/// Backlash engagement state for a gear stage with half-deadband `half_gap` (`ADR-SINEW-02`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BacklashState {
    FreePlay,
    PositiveFlankEngaged,
    NegativeFlankEngaged,
}

/// Classify backlash engagement from relative windup angle `q_motor / N - q_out` and `half_gap`.
#[must_use]
pub fn evaluate_backlash_state(relative_angle: Angle, half_gap: Angle) -> BacklashState {
    let g = half_gap.value().abs();
    let d = relative_angle.value();
    if d >= g {
        BacklashState::PositiveFlankEngaged
    } else if d <= -g {
        BacklashState::NegativeFlankEngaged
    } else {
        BacklashState::FreePlay
    }
}

/// Evaluate Coulomb stiction / kinetic friction resisting torque at joint speed `omega`.
/// Fails closed to `0.0 N*m` if any input is non-finite.
#[must_use]
pub fn evaluate_stiction_row(
    applied_torque: Torque,
    omega: AngularVelocity,
    breakaway_torque: Torque,
    coulomb_torque: Torque,
) -> Torque {
    let tau = applied_torque.value();
    let w = omega.value();
    let tb_raw = breakaway_torque.value();
    let tc_raw = coulomb_torque.value();
    if !tau.is_finite() || !w.is_finite() || !tb_raw.is_finite() || !tc_raw.is_finite() {
        return Torque::new(0.0);
    }
    let tb = tb_raw.abs();
    let tc = tc_raw.abs();
    let stiction_speed_eps = 2.0_f64.powi(-20);
    if w.abs() < stiction_speed_eps {
        // Static regime: friction opposes applied torque up to breakaway limit
        Torque::new(-tau.clamp(-tb, tb))
    } else if w > 0.0 {
        Torque::new(-tc)
    } else {
        Torque::new(tc)
    }
}
