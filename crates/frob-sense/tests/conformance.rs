#![forbid(unsafe_code)]

//! Contract conformance & deterministic sensor oracle tests for `frob-sense` (`RCB-08`, `N34-08`).

use std::fs;
use std::path::PathBuf;

use frob_core::qty::{Acceleration, Angle, AngularVelocity, Force, Length, Mass, Ratio, Time};
use frob_core::testkit::l6_l7::{assert_no_bare_float, public_signatures};
use frob_dyn::evaluate_threshold_cart_climb;
use frob_model::threshold_cart_model;
use frob_sense::{
    ContactSensorConfig, ContactSensorModel, EncoderConfig, EncoderModel, ImuNoiseConfig,
    ImuSensorModel, build_robot_encoder_bank,
};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn contract_sections_l6_and_sensor_oracles_pass() {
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

    // 1. IMU bit-exact replay + non-zero noise with identical seed
    let imu_cfg = ImuNoiseConfig {
        accel_bias: [
            Acceleration::new(0.05),
            Acceleration::new(-0.02),
            Acceleration::new(0.01),
        ],
        gyro_bias: [
            AngularVelocity::new(0.001),
            AngularVelocity::new(-0.002),
            AngularVelocity::new(0.0),
        ],
        accel_noise_std: Acceleration::new(0.1),
        gyro_noise_std: AngularVelocity::new(0.01),
        bias_walk_scale: Ratio::new(0.05),
    };
    let mut imu_a = ImuSensorModel::new(imu_cfg, 42);
    let mut imu_b = ImuSensorModel::new(imu_cfg, 42);
    let a_true = [
        Acceleration::new(0.0),
        Acceleration::new(0.0),
        Acceleration::new(9.81),
    ];
    let w_true = [
        AngularVelocity::new(0.0),
        AngularVelocity::new(0.5),
        AngularVelocity::new(0.0),
    ];
    let r_a = imu_a.sample(a_true, w_true, Time::new(0.01));
    let r_b = imu_b.sample(a_true, w_true, Time::new(0.01));
    assert_eq!(r_a, r_b);

    // 2. Encoder quantization bound & causal 2-tick latency ring buffer
    let enc_cfg = EncoderConfig {
        resolution_bits: 12,
        zero_offset: Angle::new(0.0),
        latency_ticks: 2,
        velocity_noise_std: AngularVelocity::new(0.0),
    };
    let mut enc = EncoderModel::new(enc_cfg, 7);
    let step = enc.step_angle().value();
    let e0 = enc.sample(Angle::new(0.1), AngularVelocity::new(1.0));
    let e1 = enc.sample(Angle::new(0.5), AngularVelocity::new(2.0));
    let e2 = enc.sample(Angle::new(1.0), AngularVelocity::new(3.0));
    let e3 = enc.sample(Angle::new(1.5), AngularVelocity::new(4.0));
    assert_eq!(e0.tick, 0);
    assert_eq!(e1.tick, 0); // warm-up holds first sample
    assert_eq!(e2.tick, 0); // 2 ticks behind tick 2
    assert_eq!(e3.tick, 1); // 2 ticks behind tick 3
    assert!((e3.quantized_angle.value() - 0.5).abs() <= 0.5 * step + 1e-12);

    // 3. Encoder bank from RobotModel
    let cart = threshold_cart_model("cart-60", Length::new(0.060), Mass::new(8.5)).expect("cart");
    let bank = build_robot_encoder_bank(&cart, enc_cfg, 99);
    assert_eq!(bank.len(), 2);

    // 4. Contact sensor Schmitt hysteresis + climb report bridge
    let mut contact = ContactSensorModel::new(
        ContactSensorConfig {
            engage_force: Force::new(10.0),
            release_force: Force::new(4.0),
            bounce_probability: Ratio::new(0.0),
        },
        13,
    );
    assert!(!contact.sample(Force::new(8.0)).in_contact);
    assert!(contact.sample(Force::new(12.0)).in_contact);
    assert!(contact.sample(Force::new(6.0)).in_contact); // stays latched above 4 N
    assert!(!contact.sample(Force::new(3.0)).in_contact);
    let climb = evaluate_threshold_cart_climb(0.060, 0.012, 2.4, 41.69, 0.85);
    assert!(contact.sample_from_climb_report(&climb).in_contact);

    // 5. Fail-loud / fail-closed guards on non-finite sensor inputs (no NaN-to-0.0 masking)
    let bad_imu = imu_a.sample(a_true, w_true, Time::new(f64::NAN));
    assert!(bad_imu.specific_force[0].value().is_nan());
    assert!(bad_imu.angular_rate[0].value().is_nan());

    let mut enc_zero_lat = EncoderModel::new(
        EncoderConfig {
            latency_ticks: 0,
            ..enc_cfg
        },
        17,
    );
    let bad_enc = enc_zero_lat.sample(Angle::new(f64::NAN), AngularVelocity::new(0.0));
    assert!(
        bad_enc.quantized_angle.value().is_nan(),
        "NaN angle must propagate as NaN rather than fabricating 0.0 rad"
    );

    let mut bad_contact = ContactSensorModel::new(
        ContactSensorConfig {
            engage_force: Force::new(f64::NAN),
            release_force: Force::new(4.0),
            bounce_probability: Ratio::new(0.0),
        },
        19,
    );
    let bad_c = bad_contact.sample(Force::new(100.0));
    assert!(!bad_c.in_contact);
    assert!(bad_c.fault_injected);
}
