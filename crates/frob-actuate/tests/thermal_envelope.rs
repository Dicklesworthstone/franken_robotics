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

#[test]
fn remaining_six_actuate_modules_card_dq_ladder_phs_rows_and_reference_pass() {
    use frob_actuate::card::ActuatorCard;
    use frob_actuate::convention::{
        CurrentConvention, PowerInvariantDqCurrent, normalize_to_power_invariant_iq,
    };
    use frob_actuate::ladder::{ActuatorLevel, ScreeningVerdict, screen_l1_operating_point};
    use frob_actuate::phs::{MotorPhsElement, MotorPhsState};
    use frob_actuate::reference::exact_implicit_euler_step;
    use frob_actuate::rows::{
        BacklashState, evaluate_backlash_state, evaluate_stiction_row, reflected_rotor_inertia,
    };
    use frob_core::proof::Ratio as ExactRatio;
    use frob_core::qty::{Angle, Inductance, MomentOfInertia};

    let fcard = r#"
schema = "frob.card/1"
card_id = "cart-bldc-v1"
provenance = "datasheet"
torque_constant_nm_per_a = "0.12"
phase_resistance_ohm = "0.5"
phase_inductance_h = "0.001"
rotor_inertia_kg_m2 = "0.0002"
gear_ratio = "6.0"
efficiency = "0.90"
max_phase_current_a = "15.0"
max_bus_voltage_v = "24.0"
heat_capacity_j_per_k = "80.0"
thermal_resistance_k_per_w = "2.5"
max_winding_temp_k = "393.15"
"#;
    let card = ActuatorCard::parse_toml(fcard).expect("parse .fcard");
    assert_eq!(card.digest().expect("d1"), card.digest().expect("d2"));
    assert!(!card.declares_compliance());
    assert!(card.l3_result_flags(false).is_empty());

    // Power-invariant Clarke-Park preserves copper loss R*(ia^2 + ib^2 + ic^2) == R*(id^2 + iq^2)
    let ia = Current::new(6.0);
    let ib = Current::new(-3.0);
    let ic = Current::new(-3.0);
    let dq = PowerInvariantDqCurrent::from_three_phase(ia, ib, ic, Angle::new(0.7));
    let p_abc = 0.5 * (36.0 + 9.0 + 9.0);
    assert!((dq.copper_loss(Resistance::new(0.5)).value() - p_abc).abs() < 1e-11);
    assert!(
        normalize_to_power_invariant_iq(Current::new(10.0), CurrentConvention::PhaseRms).value()
            > 17.0
    );

    // Ladder screening
    assert!(ActuatorLevel::L4PortHamiltonianReferee.enforces_first_law_ports());
    assert!(!ActuatorLevel::L4PortHamiltonianReferee.gpu_batch_compatible());
    assert_eq!(
        screen_l1_operating_point(
            Torque::new(1.2),
            Torque::new(2.0),
            Power::new(20.0),
            Power::new(200.0)
        ),
        ScreeningVerdict::PassToHigherRung
    );

    // Port-Hamiltonian implicit-midpoint energy balance closes to < 1e-12 W
    let phs = MotorPhsElement {
        inductance: Inductance::new(0.001),
        resistance: Resistance::new(0.5),
        torque_constant: TorqueConstant::new(0.12),
        rotor_inertia: MomentOfInertia::new(0.0002),
    };
    let rep = phs.step_implicit_midpoint(
        MotorPhsState {
            current: Current::new(2.0),
            rotor_speed: AngularVelocity::new(10.0),
        },
        Voltage::new(12.0),
        Torque::new(0.15),
        Time::new(0.001),
    );
    assert!(rep.structurally_passive);
    assert!(rep.power_balance_residual.value().abs() < 1e-12);

    // Solve rows: reflected inertia, backlash, stiction
    let j_ref = reflected_rotor_inertia(MomentOfInertia::new(0.0002), Ratio::new(10.0));
    assert!((j_ref.value() - 0.02).abs() < 1e-12);
    assert_eq!(
        evaluate_backlash_state(Angle::new(0.005), Angle::new(0.01)),
        BacklashState::FreePlay
    );
    let stic = evaluate_stiction_row(
        Torque::new(0.3),
        AngularVelocity::new(0.0),
        Torque::new(0.5),
        Torque::new(0.2),
    );
    assert!((stic.value() + 0.3).abs() < 1e-12);

    // Exact rational reference implicit Euler step: (1 + 1/2 * 2) / (1 + 1/2 * 1) = 2 / (3/2) = 4/3
    let x1 = exact_implicit_euler_step(
        ExactRatio::from_int(1),
        ExactRatio::from_int(2),
        ExactRatio::from_int(1),
        ExactRatio::new(1, 2).expect("1/2"),
    )
    .expect("exact step");
    assert_eq!(x1, ExactRatio::new(4, 3).expect("4/3"));
}

#[test]
fn thermal_and_motor_envelope_fail_closed_on_nan_instead_of_bypassing_current_limit() {
    let motor = MotorEnvelope {
        torque_constant: TorqueConstant::new(0.25),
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

    // NaN temperature must produce 0.0 derating and over_temperature = true (never NaN).
    assert_eq!(
        thermal.derating_factor(Temperature::new(f64::NAN)).value(),
        0.0
    );
    let bad_step = thermal.step(
        Temperature::new(f64::NAN),
        Current::new(5.0),
        Time::new(0.1),
    );
    assert!(bad_step.over_temperature);
    assert_eq!(bad_step.derate_factor.value(), 0.0);

    // NaN thermal_derate or NaN omega must fail closed to 0.0 N*m instead of hitting
    // f64::NAN.min(i_volt) == i_volt (which previously jumped to 15.0 N*m, 4x above 3.75 N*m).
    assert_eq!(
        motor
            .max_torque_at_speed(AngularVelocity::new(0.0), Ratio::new(f64::NAN))
            .value(),
        0.0
    );
    assert_eq!(
        motor
            .max_torque_at_speed(AngularVelocity::new(f64::NAN), Ratio::new(1.0))
            .value(),
        0.0
    );
    let bad_chk = motor.check_point(
        Torque::new(1.0),
        AngularVelocity::new(0.0),
        Ratio::new(f64::NAN),
    );
    assert!(!bad_chk.feasible);
    assert_eq!(bad_chk.max_available_torque.value(), 0.0);

    // Non-finite or negative dt in check_port_energy_balance must fail closed (never zero residual).
    let nan_dt = check_port_energy_balance(
        Power::new(100.0),
        Power::new(0.0),
        Power::new(0.0),
        Energy::new(0.0),
        Time::new(f64::NAN),
    );
    assert!(!nan_dt.passive_dissipation_valid);
    assert!(nan_dt.residual.value().is_nan());
    let neg_dt = check_port_energy_balance(
        Power::new(100.0),
        Power::new(0.0),
        Power::new(0.0),
        Energy::new(0.0),
        Time::new(-0.01),
    );
    assert!(!neg_dt.passive_dissipation_valid);
    assert!(neg_dt.residual.value().is_nan());

    // Non-finite current or negative internal resistance in BatteryBusModel must assert both faults.
    let bus = BatteryBusModel {
        open_circuit_voltage: Voltage::new(24.0),
        internal_resistance: Resistance::new(0.05),
        min_bus_voltage: Voltage::new(18.0),
        max_discharge_current: Current::new(40.0),
    };
    let nan_bus = bus.evaluate_bus(Current::new(f64::NAN));
    assert!(nan_bus.under_voltage_fault && nan_bus.over_current_fault);
    let bad_r_bus = BatteryBusModel {
        internal_resistance: Resistance::new(-0.05),
        ..bus
    }
    .evaluate_bus(Current::new(5.0));
    assert!(bad_r_bus.under_voltage_fault && bad_r_bus.over_current_fault);

    // L1 screening, stiction row, PHS implicit-midpoint, and gearbox must fail closed on NaN/invalid inputs
    use frob_actuate::convention::PowerInvariantDqCurrent;
    use frob_actuate::ladder::{ScreeningVerdict, screen_l1_operating_point};
    use frob_actuate::phs::{MotorPhsElement, MotorPhsState};
    use frob_actuate::rows::{evaluate_stiction_row, reflected_rotor_inertia};
    use frob_core::qty::{Inductance, MomentOfInertia};

    assert_eq!(
        screen_l1_operating_point(
            Torque::new(f64::NAN),
            Torque::new(2.0),
            Power::new(10.0),
            Power::new(100.0)
        ),
        ScreeningVerdict::RejectTorqueExceedsPeak
    );
    assert_eq!(
        screen_l1_operating_point(
            Torque::new(1.0),
            Torque::new(-2.0),
            Power::new(10.0),
            Power::new(100.0)
        ),
        ScreeningVerdict::RejectTorqueExceedsPeak
    );
    assert_eq!(
        evaluate_stiction_row(
            Torque::new(1.0),
            AngularVelocity::new(f64::NAN),
            Torque::new(0.5),
            Torque::new(0.2)
        )
        .value(),
        0.0
    );
    let phs = MotorPhsElement {
        inductance: Inductance::new(0.001),
        resistance: Resistance::new(0.5),
        torque_constant: TorqueConstant::new(0.12),
        rotor_inertia: MomentOfInertia::new(0.0002),
    };
    let bad_phs = phs.step_implicit_midpoint(
        MotorPhsState {
            current: Current::new(1.0),
            rotor_speed: AngularVelocity::new(2.0),
        },
        Voltage::new(12.0),
        Torque::new(0.1),
        Time::new(0.0),
    );
    assert!(!bad_phs.structurally_passive);
    let bad_gear = GearboxModel {
        gear_ratio: Ratio::new(f64::NAN),
        forward_efficiency: Ratio::new(0.9),
        backdrive_efficiency: Ratio::new(0.85),
    }
    .evaluate(Torque::new(1.0), AngularVelocity::new(1.0));
    assert!(bad_gear.friction_loss_power.value().is_nan());

    // Infinite PHS parameters must fail structural passivity, and NaN inductance / inertia must
    // propagate NaN rather than collapsing to 0.0 via f64::NAN.max(0.0).
    let inf_phs = MotorPhsElement {
        inductance: Inductance::new(f64::INFINITY),
        ..phs
    };
    assert!(!inf_phs.is_structurally_passive());
    let nan_phs = MotorPhsElement {
        inductance: Inductance::new(f64::NAN),
        ..phs
    };
    assert!(!nan_phs.is_structurally_passive());
    assert!(
        nan_phs
            .hamiltonian_energy(MotorPhsState {
                current: Current::new(2.0),
                rotor_speed: AngularVelocity::new(0.0),
            })
            .value()
            .is_nan()
    );
    assert!(
        reflected_rotor_inertia(MomentOfInertia::new(f64::NAN), Ratio::new(10.0))
            .value()
            .is_nan()
    );

    // Non-finite phase resistance must propagate NaN in copper_loss, and gearbox power overflow
    // must fail closed to NaN rather than masking Inf - Inf = NaN friction loss to 0.0.
    let dq = PowerInvariantDqCurrent {
        i_d: Current::new(0.0),
        i_q: Current::new(5.0),
    };
    assert!(dq.copper_loss(Resistance::new(f64::NAN)).value().is_nan());
    let overflow_gear = GearboxModel {
        gear_ratio: Ratio::new(1.0),
        forward_efficiency: Ratio::new(0.9),
        backdrive_efficiency: Ratio::new(0.85),
    }
    .evaluate(Torque::new(1e200), AngularVelocity::new(1e200));
    assert!(overflow_gear.friction_loss_power.value().is_nan());
    assert!(overflow_gear.motor_power.value().is_nan());
}

#[test]
fn compliance_card_without_element_emits_compliance_not_modelled_flag() {
    use frob_actuate::card::{ActuatorCard, COMPLIANCE_NOT_MODELLED_FLAG, CardError};

    let base_fields = r#"
schema = "frob.card/1"
card_id = "sea-joint-v1"
provenance = "bench-measured"
torque_constant_nm_per_a = "0.12"
phase_resistance_ohm = "0.5"
phase_inductance_h = "0.001"
rotor_inertia_kg_m2 = "0.0001"
gear_ratio = "9.0"
efficiency = "0.90"
max_phase_current_a = "15.0"
max_bus_voltage_v = "24.0"
heat_capacity_j_per_k = "80.0"
thermal_resistance_k_per_w = "2.5"
max_winding_temp_k = "393.15"
"#;

    // 1. Rigid card without compliance field emits no compliance flag on L3.
    let rigid = ActuatorCard::parse_toml(base_fields).expect("parse rigid .fcard");
    assert!(!rigid.declares_compliance());
    assert!(rigid.series_stiffness.is_none());
    assert!(rigid.l3_result_flags(false).is_empty());
    assert!(rigid.l3_result_flags(true).is_empty());

    // 2. Card declaring `series_stiffness_nm_per_rad` is admitted descriptively from the start
    //    (BD-069 / N15b-19 Round-4 Lead Ruling Note #1) and flags L3 results when the compliant
    //    element (N15b-18) is not in the build.
    let compliant_toml = format!("{base_fields}series_stiffness_nm_per_rad = \"100.0\"\n");
    let compliant = ActuatorCard::parse_toml(&compliant_toml).expect("parse compliant .fcard");
    assert!(compliant.declares_compliance());
    assert_eq!(
        compliant
            .series_stiffness
            .expect("series_stiffness")
            .value(),
        100.0
    );
    assert_eq!(
        compliant.l3_result_flags(false),
        vec![COMPLIANCE_NOT_MODELLED_FLAG]
    );
    assert_eq!(
        compliant.l3_result_flags(false),
        vec!["compliance not modelled"]
    );
    assert!(compliant.l3_result_flags(true).is_empty());
    assert_ne!(
        rigid.digest().expect("rigid digest"),
        compliant.digest().expect("compliant digest")
    );

    // 3. Alias `series_stiffness` is equally admitted and produces the same canonical digest.
    let alias_toml = format!("{base_fields}series_stiffness = \"100.0\"\n");
    let alias = ActuatorCard::parse_toml(&alias_toml).expect("parse alias compliant .fcard");
    assert!(alias.declares_compliance());
    assert_eq!(
        alias.digest().expect("alias digest"),
        compliant.digest().expect("compliant digest")
    );
    assert_eq!(
        alias.l3_result_flags(false),
        vec![COMPLIANCE_NOT_MODELLED_FLAG]
    );

    // 4. Non-positive, non-finite, or duplicate stiffness keys are refused.
    for bad in [
        format!("{base_fields}series_stiffness_nm_per_rad = \"0.0\"\n"),
        format!("{base_fields}series_stiffness = \"-50.0\"\n"),
        format!("{base_fields}series_stiffness = \"NaN\"\n"),
        format!(
            "{base_fields}series_stiffness_nm_per_rad = \"100.0\"\nseries_stiffness = \"100.0\"\n"
        ),
    ] {
        let err = ActuatorCard::parse_toml(&bad).expect_err("invalid compliance card must fail");
        assert!(matches!(
            err,
            CardError::PassivityViolation(_) | CardError::InvalidField { .. }
        ));
    }
}

#[test]
fn thermal_ode_avoids_cancellation_bus_flags_overflow_and_negative_passivity_returns_nan() {
    use frob_actuate::convention::PowerInvariantDqCurrent;
    use frob_actuate::phs::{MotorPhsElement, MotorPhsState};
    use frob_actuate::rows::reflected_rotor_inertia;
    use frob_core::qty::{Inductance, MomentOfInertia};

    // 1. Insulated/high-R_th winding already above max_temp (400 K) at 1 kHz step:
    //    t_eq + (temp - t_eq) * decay previously cancelled to 0.0 K (derate = 1.0, over_temp = false).
    let insulated = ThermalModel {
        winding_resistance: Resistance::new(0.4),
        thermal_resistance: ThermalResistance::new(1.0e14),
        heat_capacity: HeatCapacity::new(40.0),
        ambient_temp: Temperature::new(298.15),
        derate_start_temp: Temperature::new(353.15),
        max_temp: Temperature::new(393.15),
    };
    let step = insulated.step(
        Temperature::new(400.0),
        Current::new(1000.0),
        Time::new(0.001),
    );
    assert!(step.over_temperature);
    assert_eq!(step.derate_factor.value(), 0.0);
    assert!(
        (step.next_temp.value() - 410.0).abs() < 1.0e-6,
        "expected ~410.0 K, got {}",
        step.next_temp.value()
    );

    // dt = 0.0 at huge current must keep temp = 400.0 K (not cancel to 0.0 K).
    let standard = ThermalModel {
        thermal_resistance: ThermalResistance::new(2.0),
        ..insulated
    };
    let zero_dt = standard.step(Temperature::new(400.0), Current::new(5.0e9), Time::new(0.0));
    assert!(zero_dt.over_temperature);
    assert_eq!(zero_dt.derate_factor.value(), 0.0);
    assert!((zero_dt.next_temp.value() - 400.0).abs() < 1.0e-9);

    // 2. BatteryBusModel must flag overflowing regenerative power/loss and negative discharge limit.
    let bus = BatteryBusModel {
        open_circuit_voltage: Voltage::new(24.0),
        internal_resistance: Resistance::new(0.05),
        min_bus_voltage: Voltage::new(18.0),
        max_discharge_current: Current::new(40.0),
    };
    let regen_overflow = bus.evaluate_bus(Current::new(-1.0e200));
    assert!(regen_overflow.over_current_fault);
    assert!(regen_overflow.under_voltage_fault);

    let neg_limit_bus = BatteryBusModel {
        max_discharge_current: Current::new(-10.0),
        ..bus
    };
    assert!(
        neg_limit_bus
            .evaluate_bus(Current::new(-20.0))
            .over_current_fault
    );

    // 3. Negative R / L / J must return NaN rather than clamping to 0.0 (masking passivity violation).
    let dq = PowerInvariantDqCurrent {
        i_d: Current::new(0.0),
        i_q: Current::new(10.0),
    };
    assert!(dq.copper_loss(Resistance::new(-0.5)).value().is_nan());

    let bad_phs = MotorPhsElement {
        inductance: Inductance::new(-0.001),
        resistance: Resistance::new(0.5),
        torque_constant: TorqueConstant::new(0.12),
        rotor_inertia: MomentOfInertia::new(0.0002),
    };
    assert!(
        bad_phs
            .hamiltonian_energy(MotorPhsState {
                current: Current::new(10.0),
                rotor_speed: AngularVelocity::new(0.0),
            })
            .value()
            .is_nan()
    );
    assert!(
        reflected_rotor_inertia(MomentOfInertia::new(-0.001), Ratio::new(10.0))
            .value()
            .is_nan()
    );
}
