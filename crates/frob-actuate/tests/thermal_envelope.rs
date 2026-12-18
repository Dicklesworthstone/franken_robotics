#![forbid(unsafe_code)]

//! Owned integration test suite for `RCB-07A` AC2/AC6 (`frob-actuate`):
//! Motor torque-speed-voltage envelope, four-quadrant gearbox loss, battery bus sag,
//! winding `I^2 R` thermal derating, and First-Law port-Hamiltonian energy balance.

use frob_actuate::balance::check_port_energy_balance;
use frob_actuate::bus::BatteryBusModel;
use frob_actuate::envelope::MotorEnvelope;
use frob_actuate::thermal::ThermalModel;
use frob_actuate::transmission::GearboxModel;
use frob_core::qty::{
    AngularVelocity, Current, Energy, HeatCapacity, Power, Ratio, Resistance, Temperature,
    ThermalResistance, Time, Torque, TorqueConstant, Voltage,
};

#[test]
fn actuator_thermal_envelope_gearbox_bus_and_port_balance_close_consistently() {
    let motor = MotorEnvelope {
        torque_constant: TorqueConstant::new(0.12),
        phase_resistance: Resistance::new(0.4),
        max_bus_voltage: Voltage::new(24.0),
        max_phase_current: Current::new(15.0),
    };
    let thermal = ThermalModel {
        winding_resistance: Resistance::new(0.4),
        thermal_resistance: ThermalResistance::new(2.0),
        heat_capacity: HeatCapacity::new(40.0),
        ambient_temp: Temperature::new(298.15),
        derate_start_temp: Temperature::new(353.15),
        max_temp: Temperature::new(393.15),
    };
    let gear = GearboxModel {
        gear_ratio: Ratio::new(6.0),
        forward_efficiency: Ratio::new(0.90),
        backdrive_efficiency: Ratio::new(0.85),
    };
    let bus = BatteryBusModel {
        open_circuit_voltage: Voltage::new(24.0),
        internal_resistance: Resistance::new(0.05),
        min_bus_voltage: Voltage::new(18.0),
        max_discharge_current: Current::new(40.0),
    };

    // 1. Threshold Cart 60 mm wheel climb point: 1.2 N*m output @ 4 rad/s -> gearbox -> motor
    let flow = gear.evaluate(Torque::new(1.2), AngularVelocity::new(4.0));
    assert!(flow.friction_loss_power.value() > 0.0);
    assert!(
        (flow.motor_power.value() - (flow.output_power.value() + flow.friction_loss_power.value()))
            .abs()
            < 1e-12
    );

    let env_ok = motor.check_point(flow.motor_torque, flow.motor_speed, Ratio::new(1.0));
    assert!(env_ok.feasible);

    // 2. Thermal step under sustained 10 A load raises temperature smoothly & derates above start_temp
    let mut t = thermal.ambient_temp;
    for _ in 0..200 {
        let out = thermal.step(t, Current::new(10.0), Time::new(1.0));
        t = out.next_temp;
    }
    let eq = thermal.steady_state_temperature(Current::new(10.0));
    assert!(t.value() > thermal.ambient_temp.value() && t.value() <= eq.value() + 1e-9);
    assert!(thermal.derating_factor(Temperature::new(373.15)).value() < 1.0);
    assert_eq!(
        thermal.derating_factor(Temperature::new(400.0)).value(),
        0.0
    );

    // 3. Battery bus sags cleanly without fault at 10 A, faults under 150 A short
    let b_ok = bus.evaluate_bus(Current::new(10.0));
    assert!(!b_ok.under_voltage_fault && !b_ok.over_current_fault);
    let b_short = bus.evaluate_bus(Current::new(150.0));
    assert!(b_short.under_voltage_fault && b_short.over_current_fault);

    // 4. First-Law port-Hamiltonian energy balance closes to < 1e-12 J
    let p_elec = Power::new(env_ok.required_voltage.value() * env_ok.required_current.value());
    let p_joule = thermal.joule_power(env_ok.required_current);
    let bal = check_port_energy_balance(
        p_elec,
        env_ok.mechanical_power,
        p_joule,
        Energy::new(0.0),
        Time::new(1.0 / 480.0),
    );
    assert!(bal.passive_dissipation_valid);
    assert!(bal.residual.value().abs() < 1e-12);
}
