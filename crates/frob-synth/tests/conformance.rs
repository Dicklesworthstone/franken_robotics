#![forbid(unsafe_code)]

//! Contract conformance & bounded co-synthesis oracle tests for `frob-synth` (`RCB-09`, `N34-08`).

use std::fs;
use std::path::PathBuf;

use frob_actuate::envelope::MotorEnvelope;
use frob_control::PdGains;
use frob_core::auth::NoAuthorization;
use frob_core::qty::{
    Current, Force, FrictionCoefficient, Length, Resistance, Torque, TorqueConstant, Voltage,
};
use frob_core::testkit::l6_l7::{assert_no_bare_float, public_signatures};
use frob_synth::{CoSynthesisSpec, run_bounded_co_synthesis};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn contract_sections_l6_and_co_synthesis_pass() {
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

    let base_fbot = "\
name = \"threshold-cart\"
family = \"wheeled-cart\"
wheel_radius = 60 mm
chassis_mass = 8.5 kg
axle_torque = 2.4 N*m
";
    let motor = MotorEnvelope {
        torque_constant: TorqueConstant::new(0.25),
        phase_resistance: Resistance::new(0.4),
        max_bus_voltage: Voltage::new(24.0),
        max_phase_current: Current::new(15.0),
    };
    let spec = CoSynthesisSpec {
        base_fbot_source: base_fbot.to_owned(),
        motor,
        wheel_radius_candidates: vec![Length::new(0.060), Length::new(0.075)],
        axle_torque_candidates: vec![Torque::new(2.0), Torque::new(2.4), Torque::new(3.0)],
        gain_candidates: vec![PdGains { kp: 12.0, kd: 1.5 }],
        lip_height: Length::new(0.012),
        front_axle_load: Force::new(41.69),
        friction: FrictionCoefficient::new(0.85),
        max_torque_budget: Torque::new(4.0),
    };

    let report = run_bounded_co_synthesis(&spec).expect("co-synthesis");
    assert_eq!(report.evaluated_count, 6);
    assert!(report.feasible_count >= 1);
    assert_eq!(report.authorization, NoAuthorization::VALUE);
    assert_eq!(report.reality_line, "reality: no-claim");
    assert!(
        report
            .authorization_json()
            .contains("\"sim_to_real_certified\":false")
    );

    let best = report
        .best_feasible
        .as_ref()
        .expect("best feasible candidate");
    assert!(best.feasible);
    assert!(best.model_id.is_some());
    assert!(best.report.overall_pass);
    assert_eq!(best.report.stages.len(), 8);
}

#[test]
fn co_synthesis_rejects_invalid_and_over_budget_pd_gains() {
    let base_fbot = "\
name = \"threshold-cart\"
family = \"wheeled-cart\"
wheel_radius = 60 mm
chassis_mass = 8.5 kg
axle_torque = 2.4 N*m
";
    let motor = MotorEnvelope {
        torque_constant: TorqueConstant::new(0.25),
        phase_resistance: Resistance::new(0.4),
        max_bus_voltage: Voltage::new(24.0),
        max_phase_current: Current::new(15.0),
    };
    let spec = CoSynthesisSpec {
        base_fbot_source: base_fbot.to_owned(),
        motor,
        wheel_radius_candidates: vec![Length::new(0.075)],
        axle_torque_candidates: vec![Torque::new(2.4)],
        gain_candidates: vec![
            PdGains { kp: -10.0, kd: 1.0 },
            PdGains {
                kp: f64::NAN,
                kd: 1.0,
            },
            PdGains { kp: 12.0, kd: -0.5 },
            PdGains { kp: 500.0, kd: 1.0 }, // 500 * 0.05 rad = 25 N*m > 4 N*m budget
            PdGains { kp: 12.0, kd: 1.5 },
        ],
        lip_height: Length::new(0.012),
        front_axle_load: Force::new(41.69),
        friction: FrictionCoefficient::new(0.85),
        max_torque_budget: Torque::new(4.0),
    };

    let report = run_bounded_co_synthesis(&spec).expect("co-synthesis");
    assert_eq!(report.evaluated_count, 5);
    assert_eq!(report.feasible_count, 1);
    let best = report
        .best_feasible
        .as_ref()
        .expect("valid gain must win over invalid gains");
    assert_eq!(best.gains, PdGains { kp: 12.0, kd: 1.5 });
}
