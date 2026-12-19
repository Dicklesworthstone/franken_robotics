#![deny(unsafe_code)]

//! Golden schema, Galois safety typestate, and negative-control integration tests
//! for `RCB-070` (`crates/frob-core/src/m1_contracts.rs`).

use frob_core::m1_contracts::{
    ActuatorEnvelopeView, BodyDescriptor, CertWireEnvelope, ContactEnergyTelemetry,
    ContactImpulseRecord, ContractError, ModelId, Proposed, RunId, ShieldGate, SignedPermutation,
    SymmetryGroupTag, TorqueCmd, require_schema_version,
};
use frob_core::proof::Ratio;
use frob_core::refusal::RefusalCode;

#[test]
fn model_id_symmetry_and_c03_inertia_cone() {
    let m1 = ModelId::from_canonical_bytes(b"cart-2wd-v1");
    let m2 = ModelId::from_canonical_bytes(b"cart-2wd-v1");
    assert_eq!(m1, m2);
    assert_eq!(m1.as_str().len(), 64);
    assert_eq!(SymmetryGroupTag::C2.as_wire(), "C2");
    assert_eq!(SymmetryGroupTag::Dn(4).as_wire(), "D4");

    let valid_perm = SignedPermutation {
        target_index: vec![1, 0],
        signs: vec![-1, -1],
    };
    assert!(valid_perm.validate().is_ok());

    let bad_perm = SignedPermutation {
        target_index: vec![0, 0],
        signs: vec![1, 1],
    };
    assert!(matches!(
        bad_perm.validate(),
        Err(ContractError::InvalidSymmetry { .. })
    ));

    let good_body = BodyDescriptor {
        name: "chassis".to_owned(),
        mass_kg: 14.0,
        com_m: [0.0, 0.0, 0.0],
        principal_inertia_kg_m2: [0.4, 0.5, 0.7],
    };
    assert!(good_body.validate_inertia_cone().is_ok());

    // Negative control: violates C-03 triangle inequality (0.1 + 0.1 < 0.9)
    let bad_body = BodyDescriptor {
        name: "impossible".to_owned(),
        mass_kg: 1.0,
        com_m: [0.0, 0.0, 0.0],
        principal_inertia_kg_m2: [0.1, 0.1, 0.9],
    };
    assert!(matches!(
        bad_body.validate_inertia_cone(),
        Err(ContractError::InvalidInertiaCone { .. })
    ));
}

#[test]
fn shield_gate_certifies_and_clamps_proposed_torques() {
    let gate = ShieldGate::new(vec![
        ActuatorEnvelopeView {
            joint_name: "left_wheel".to_owned(),
            torque_max_nm: 10.0,
            velocity_max_rad_s: 20.0,
            power_max_w: 200.0,
            temp_limit_c: 85.0,
        },
        ActuatorEnvelopeView {
            joint_name: "right_wheel".to_owned(),
            torque_max_nm: 10.0,
            velocity_max_rad_s: 20.0,
            power_max_w: 200.0,
            temp_limit_c: 85.0,
        },
    ]);

    let checked = gate
        .certify_torques(Proposed::new(TorqueCmd {
            torques_nm: vec![15.0, -4.0],
            tick: 42,
        }))
        .expect("finite torque command certified");
    assert_eq!(checked.inner().torques_nm, vec![10.0, -4.0]);
    assert_eq!(checked.clamped_channels(), 1);
    assert_eq!(checked.shield_receipt_hex().len(), 64);
    assert!(!checked.no_authorization().execution_authorized.as_bool());

    // Negative control: NaN torque refused fail-closed with FROB-REF-701
    let err = gate
        .certify_torques(Proposed::new(TorqueCmd {
            torques_nm: vec![f64::NAN, 1.0],
            tick: 43,
        }))
        .expect_err("NaN torque must fail closed");
    assert_eq!(err.code, RefusalCode::FrobRef701);
}

#[test]
fn contact_lorentz_cone_noether_residual_and_cert_wire_int53_rule() {
    let rec = ContactImpulseRecord {
        body_a: "wheel".to_owned(),
        body_b: "floor".to_owned(),
        normal_impulse_ns: 10.0,
        tangent_impulse_ns: [3.0, 4.0], // norm = 5.0 <= 0.6 * 10.0
        friction_mu: 0.6,
    };
    assert!(rec.inside_lorentz_cone(1e-12));

    let slip_violation = ContactImpulseRecord {
        tangent_impulse_ns: [6.0, 8.0], // norm = 10.0 > 6.0
        ..rec
    };
    assert!(!slip_violation.inside_lorentz_cone(1e-12));

    let energy = ContactEnergyTelemetry {
        delta_t_j: 2.5,
        delta_v_j: 1.5,
        w_act_j: 5.0,
        d_fric_j: 0.6,
        d_impact_j: 0.3,
        d_reg_j: 0.1,
        solver_fallback: None,
        symmetry_bypass_reason: None,
    };
    assert!(energy.energy_residual_j().abs() <= 1e-12);

    let mid = ModelId::from_canonical_bytes(b"g1");
    let rid = RunId::from_seed_and_model(&mid, 7, "referee");
    assert_eq!(rid.as_str().len(), 64);

    // Wire serialization of >2^53 integer as decimal string (formats.toml Rule 4)
    let env = CertWireEnvelope {
        schema: CertWireEnvelope::SCHEMA.to_owned(),
        claim_id: "CLM-M1-01".to_owned(),
        proof_kind: "lp-farkas".to_owned(),
        exact_bound: Ratio::new(3, 4).expect("ratio 3/4"),
        large_nonce: 9_007_199_254_740_999_i128,
        no_auth: frob_core::auth::NoAuthorization::new(),
    };
    let bytes = env.to_canonical_bytes().expect("canonical cert wire");
    let text = std::str::from_utf8(bytes.as_bytes()).expect("utf8");
    assert!(text.contains(r#""schema":"frob.cert/1""#));
    assert!(text.contains(r#""large_nonce":"9007199254740999""#));
    assert!(text.contains(r#""execution_authorized":false"#));

    // Negative control: bumped schema version refused
    assert!(matches!(
        require_schema_version("frob.cert/1", "frob.cert/2"),
        Err(ContractError::UnsupportedSchemaVersion { .. })
    ));
}

#[test]
fn m1_contracts_fail_closed_on_nonfinite_com_tol_and_canonicalize_signed_zero_receipt() {
    let nan_com = BodyDescriptor {
        name: "bad_com".to_owned(),
        mass_kg: 1.0,
        com_m: [0.0, f64::NAN, 0.0],
        principal_inertia_kg_m2: [0.2, 0.2, 0.2],
    };
    assert!(matches!(
        nan_com.validate_inertia_cone(),
        Err(ContractError::InvalidInertiaCone { .. })
    ));

    let rec = ContactImpulseRecord {
        body_a: "wheel".to_owned(),
        body_b: "floor".to_owned(),
        normal_impulse_ns: 10.0,
        tangent_impulse_ns: [3.0, 4.0],
        friction_mu: 0.6,
    };
    assert!(!rec.inside_lorentz_cone(f64::NAN));
    assert!(!rec.inside_lorentz_cone(f64::INFINITY));
    assert!(!rec.inside_lorentz_cone(-1e-9));

    let gate = ShieldGate::new(vec![ActuatorEnvelopeView {
        joint_name: "j0".to_owned(),
        torque_max_nm: 10.0,
        velocity_max_rad_s: 20.0,
        power_max_w: 200.0,
        temp_limit_c: 85.0,
    }]);
    let pos_z = gate
        .certify_torques(Proposed::new(TorqueCmd {
            torques_nm: vec![0.0],
            tick: 7,
        }))
        .expect("+0.0");
    let neg_z = gate
        .certify_torques(Proposed::new(TorqueCmd {
            torques_nm: vec![-0.0],
            tick: 7,
        }))
        .expect("-0.0");
    assert_eq!(pos_z.shield_receipt_hex(), neg_z.shield_receipt_hex());
}
