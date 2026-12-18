#![forbid(unsafe_code)]

//! Contract conformance & Miner/Arrhenius lifecycle oracle tests for `frob-lifecycle` (`RCB-09`).

use std::fs;
use std::path::PathBuf;

use frob_actuate::thermal::ThermalModel;
use frob_core::auth::NoAuthorization;
use frob_core::evidence::EvidenceClass;
use frob_core::qty::{
    Current, HeatCapacity, Length, Mass, Ratio, Resistance, Temperature, ThermalResistance, Time,
    Torque,
};
use frob_core::testkit::l6_l7::{assert_no_bare_float, public_signatures};
use frob_foundry::{
    ToleranceContributor, build_non_authorizing_packet, compute_worst_case_stackup,
};
use frob_lifecycle::{DutyCycleBin, LifecycleSpec, evaluate_lifecycle};
use frob_model::threshold_cart_model;

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn contract_sections_l6_and_lifecycle_oracles_pass() {
    let md = fs::read_to_string(crate_dir().join("CONTRACT.md")).expect("read CONTRACT.md");
    let h2: Vec<&str> = md
        .lines()
        .filter_map(|l| l.strip_prefix("## "))
        .map(str::trim)
        .collect();
    assert_eq!(
        h2,
        vec![
            "Purpose",
            "Inputs",
            "Outputs",
            "Invariants",
            "Refusals",
            "Determinism class",
            "Evidence class of outputs",
            "Validity domain",
            "Oracles",
            "Known gaps",
        ]
    );
    let sigs = public_signatures(crate_dir());
    let contract_toml =
        fs::read_to_string(crate_dir().join("contract.toml")).expect("read contract.toml");
    assert_no_bare_float(&sigs, &contract_toml);

    let cart = threshold_cart_model("cart-75", Length::new(0.075), Mass::new(8.5)).expect("cart");
    let stackup = compute_worst_case_stackup(&[ToleranceContributor {
        part_name: "axle_bore".to_owned(),
        nominal: Length::new(0.012),
        half_width: Length::new(0.0001),
    }]);
    let packet = build_non_authorizing_packet("cart-75-rev1", &cart, stackup);

    let spec = LifecycleSpec {
        reference_torque: Torque::new(2.0),
        reference_cycles: 1000,
        sn_exponent: Ratio::new(3.0),
        reference_temperature: Temperature::new(350.0),
        halving_interval: Temperature::new(10.0),
        reference_thermal_life: Time::new(1000.0),
    };

    // 1. Exact Palmgren-Miner identity at tau == tau_ref and Arrhenius 10K doubling check
    let bins = [
        DutyCycleBin {
            torque: Torque::new(2.0),
            temperature: Temperature::new(360.0), // +10 K => 2x thermal aging rate
            duration: Time::new(100.0),           // 100 * 2 / 1000 = 0.20 thermal damage
            load_cycles: 500,                     // 500 / 1000 = 0.50 mechanical damage
        },
        DutyCycleBin {
            torque: Torque::new(2.0),
            temperature: Temperature::new(350.0), // +0 K => 1x rate
            duration: Time::new(100.0),           // 100 / 1000 = 0.10 thermal damage
            load_cycles: 500,                     // 500 / 1000 = 0.50 mechanical damage
        },
    ];
    let res = evaluate_lifecycle(&spec, &bins, Some(&packet), &[]);
    assert_eq!(res.class(), EvidenceClass::Estimated);
    let v = res.value();
    assert_eq!(v.model_id, Some(cart.model_id.clone()));
    assert_eq!(v.packet_name.as_deref(), Some("cart-75-rev1"));
    assert_eq!(v.authorization, NoAuthorization::VALUE);
    assert_eq!(v.reality_line, "reality: no-claim");
    assert!(
        v.authorization_json()
            .contains("\"execution_authorized\":false")
    );
    assert!((v.mechanical_damage.value() - 1.0).abs() < 1e-12);
    assert!((v.thermal_damage.value() - 0.3).abs() < 1e-12);
    assert!((v.combined_damage.value() - 1.3).abs() < 1e-12);
    assert!(v.retirement_recommended);
    assert_eq!(v.remaining_life_fraction.value(), 0.0);

    // 2. Integration with frob-actuate ThermalStepOutcome
    let tm = ThermalModel {
        winding_resistance: Resistance::new(0.5),
        thermal_resistance: ThermalResistance::new(2.0),
        heat_capacity: HeatCapacity::new(50.0),
        ambient_temp: Temperature::new(300.0),
        derate_start_temp: Temperature::new(350.0),
        max_temp: Temperature::new(400.0),
    };
    let step = tm.step(Temperature::new(310.0), Current::new(4.0), Time::new(10.0));
    let bin = DutyCycleBin::from_thermal_step(Torque::new(1.0), &step, Time::new(10.0), 10);
    let light = evaluate_lifecycle(&spec, &[bin], None, &[]);
    assert_eq!(light.class(), EvidenceClass::Estimated);
    assert!(!light.value().retirement_recommended);
    assert!(light.value().remaining_life_fraction.value() > 0.99);
}

#[test]
fn lifecycle_fails_closed_on_extreme_overload_and_non_finite_inputs() {
    let spec = LifecycleSpec {
        reference_torque: Torque::new(2.0),
        reference_cycles: 1000,
        sn_exponent: Ratio::new(3.0),
        reference_temperature: Temperature::new(350.0),
        halving_interval: Temperature::new(10.0),
        reference_thermal_life: Time::new(1000.0),
    };

    // Extreme overload must saturate to infinite damage and recommend retirement
    // rather than underflowing N_i to 0.0 and silently dropping damage.
    let overload = [DutyCycleBin {
        torque: Torque::new(1e200),
        temperature: Temperature::new(350.0),
        duration: Time::new(1.0),
        load_cycles: 1,
    }];
    let overload_res = evaluate_lifecycle(&spec, &overload, None, &[]);
    assert!(overload_res.value().retirement_recommended);
    assert_eq!(overload_res.value().remaining_life_fraction.value(), 0.0);
    assert!(!overload_res.value().combined_damage.value().is_finite());

    // Non-finite telemetry bin must fail closed, never report 100% remaining life.
    let nan_bin = [DutyCycleBin {
        torque: Torque::new(f64::NAN),
        temperature: Temperature::new(350.0),
        duration: Time::new(10.0),
        load_cycles: 5,
    }];
    let nan_res = evaluate_lifecycle(&spec, &nan_bin, None, &[]);
    assert!(nan_res.value().retirement_recommended);
    assert_eq!(nan_res.value().remaining_life_fraction.value(), 0.0);

    // Invalid spec (zero reference_cycles) must also fail closed.
    let bad_spec = LifecycleSpec {
        reference_cycles: 0,
        ..spec
    };
    let bad_spec_res = evaluate_lifecycle(&bad_spec, &[], None, &[]);
    assert!(bad_spec_res.value().retirement_recommended);
    assert_eq!(bad_spec_res.value().remaining_life_fraction.value(), 0.0);
}
