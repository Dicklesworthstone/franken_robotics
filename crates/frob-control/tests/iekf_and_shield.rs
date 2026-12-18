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
