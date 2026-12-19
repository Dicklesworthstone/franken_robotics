#![forbid(unsafe_code)]

//! Owned integration tests for `frob-control` SE2(3) Right-Invariant EKF & Galois safety shield (`RCB-07C`).

use frob_actuate::envelope::MotorEnvelope;
use frob_control::{
    GaloisActuatorShield, NisGateOutcome, RightInvariantEkf, Se23State, ThresholdCartController,
};
use frob_core::qty::{Current, Resistance, TorqueConstant, Voltage};

#[test]
fn iekf_se23_preserves_so3_and_rejects_high_nis_slip_while_galois_shield_clamps_torques() {
    // 1. Right-Invariant EKF on SE2(3)
    let mut ekf = RightInvariantEkf::new(Se23State::default(), 11.345);
    for _ in 0..100 {
        ekf.propagate_imu([0.1, -0.2, 0.3], [0.0, 0.0, 9.80665], 0.005);
    }
    assert!(ekf.rotation_orthogonality_error() < 1e-11);

    // Nominal stance velocity update accepted
    let ok = ekf.update_contact_velocity([0.05, -0.02, 0.01]);
    assert!(matches!(ok, NisGateOutcome::Accepted { .. }));
    let v_before_slip = ekf.state.v;

    // Negative control: severe 12 m/s foot-slip outlier rejected by chi^2 NIS gate
    let slip = ekf.update_contact_velocity([12.0, -5.0, 0.0]);
    assert!(matches!(slip, NisGateOutcome::SlipRejected { .. }));
    assert_eq!(ekf.state.v, v_before_slip);

    // 2. Galois actuator safety shield clamps over-torqued Proposed<TorqueCmd> into Checked<TorqueCmd>
    let motor = MotorEnvelope {
        torque_constant: TorqueConstant::new(0.12),
        phase_resistance: Resistance::new(0.5),
        max_phase_current: Current::new(10.0),
        max_bus_voltage: Voltage::new(24.0),
    };
    let shield = GaloisActuatorShield::new(
        vec!["left_front".to_owned(), "right_front".to_owned()],
        vec![motor, motor],
    );
    let ctrl = ThresholdCartController::new(5.0, 1.2);
    // Demand huge velocity error -> raw proposed torque exceeds 1.2 N*m motor ceiling
    let proposed = ctrl.propose_drive([0.0, 0.0], [10.0, 10.0], 42);
    assert!(proposed.inner().torques_nm[0] > 1.2);

    let checked = shield
        .certify(proposed, &[4.0, 4.0], &[1.0, 1.0])
        .expect("certify through Galois shield");
    assert_eq!(checked.clamped_channels(), 2);
    assert!((checked.inner().torques_nm[0] - 1.2).abs() < 1e-9);
    assert!((checked.inner().torques_nm[1] - 1.2).abs() < 1e-9);
    assert_eq!(checked.shield_receipt_hex().len(), 64);
}

#[test]
fn galois_shield_fails_closed_to_zero_torque_on_missing_or_nan_telemetry() {
    let motor = MotorEnvelope {
        torque_constant: TorqueConstant::new(0.25),
        phase_resistance: Resistance::new(0.4),
        max_phase_current: Current::new(15.0),
        max_bus_voltage: Voltage::new(24.0),
    };
    let shield = GaloisActuatorShield::new(
        vec!["left_front".to_owned(), "right_front".to_owned()],
        vec![motor, motor],
    );
    let ctrl = ThresholdCartController::new(5.0, 2.0);

    // Joint 0 has NaN thermal_derate; Joint 1 has missing thermal_derate (truncated slice).
    // Both channels must fail closed to 0.0 N*m instead of bypassing phase current limits or
    // defaulting to 1.0 thermal headroom.
    let proposed = ctrl.propose_drive([0.0, 0.0], [10.0, 10.0], 7);
    let checked = shield
        .certify(proposed, &[0.0, 0.0], &[f64::NAN])
        .expect("shield seals zero-torque safe clamp");
    assert_eq!(checked.clamped_channels(), 2);
    assert_eq!(checked.inner().torques_nm[0], 0.0);
    assert_eq!(checked.inner().torques_nm[1], 0.0);

    // Joint 0 has NaN omega, Joint 1 has valid telemetry -> only Joint 0 clamps to 0.0.
    let proposed2 = ctrl.propose_drive([0.0, 0.0], [10.0, 10.0], 8);
    let checked2 = shield
        .certify(proposed2, &[f64::NAN, 0.0], &[1.0, 1.0])
        .expect("shield seals mixed telemetry");
    assert_eq!(checked2.inner().torques_nm[0], 0.0);
    assert!((checked2.inner().torques_nm[1] - 3.75).abs() < 1e-9);
}

#[test]
fn iekf_nis_gate_and_imu_propagate_fail_closed_on_nan_threshold_or_nonfinite_inputs() {
    // Regression: NaN threshold must NEVER allow `nis > NaN == false` to accept foot-slip outliers.
    let mut ekf = RightInvariantEkf::new(Se23State::default(), f64::NAN);
    let before = ekf.state;
    let out = ekf.update_contact_velocity([25.0, -10.0, 0.0]);
    assert!(matches!(out, NisGateOutcome::SlipRejected { .. }));
    assert_eq!(ekf.state, before);

    // Non-finite IMU inputs or negative dt must leave state uncorrupted.
    ekf.propagate_imu([f64::NAN, 0.0, 0.0], [0.0, 0.0, 9.80665], 0.01);
    assert_eq!(ekf.state, before);
    ekf.propagate_imu([0.1, 0.2, 0.3], [0.0, 0.0, 9.80665], -0.01);
    assert_eq!(ekf.state, before);
    // Overflowing dt must leave state uncorrupted instead of writing Inf/NaN into p/v.
    ekf.propagate_imu([0.1, 0.0, 0.0], [1.0, 0.0, 9.80665], 1e200);
    assert_eq!(ekf.state, before);

    // so3_exp must remain strictly finite and orthogonal even at huge finite angle vector 1e200.
    let mut big_ekf = RightInvariantEkf::new(Se23State::default(), 11.345);
    big_ekf.state.r = frob_control::iekf_se23::so3_exp([1e200, 0.0, 0.0]);
    assert!(
        big_ekf
            .state
            .r
            .iter()
            .flat_map(|row| row.iter())
            .all(|x| x.is_finite())
    );
    assert!(big_ekf.rotation_orthogonality_error() < 1e-12);
}
