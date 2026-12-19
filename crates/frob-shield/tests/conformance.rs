#![forbid(unsafe_code)]

//! Contract conformance & CBF + Sinkhorn fail-closed shield tests for `frob-shield` (`RCB-19`, `RCB-09`).

use std::fs;
use std::path::PathBuf;

use frob_actuate::envelope::MotorEnvelope;
use frob_control::MorphPolicyConfig;
use frob_core::auth::NoAuthorization;
use frob_core::qty::{
    AngularVelocity, Current, Ratio, Resistance, Torque, TorqueConstant, Voltage,
};
use frob_core::testkit::l6_l7::{assert_no_bare_float, public_signatures};
use frob_shield::{CbfBarrierState, ShieldedMorphDecision, morph_and_guard_policy};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn test_motor() -> MotorEnvelope {
    MotorEnvelope {
        torque_constant: TorqueConstant::new(0.25),
        phase_resistance: Resistance::new(0.5),
        max_bus_voltage: Voltage::new(24.0),
        max_phase_current: Current::new(10.0),
    }
}

#[test]
fn contract_sections_l6_and_cbf_sinkhorn_guard_pass() {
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

    let a = [0.6, 0.4];
    let b = [0.3, 0.7];
    // Shifted cost matrix: exp(-1.0 / 1e-3) = exp(-1000) underflows naive Sinkhorn to 0.0,
    // while log-domain Sinkhorn (spread 0.005 / 1e-3 = 5) converges within K <= 32 (15 iters).
    let cost = [1.0, 1.005, 1.005, 1.0];
    let basis = [Torque::new(1.0), Torque::new(2.0)];
    let motors = [test_motor(), test_motor()];
    let names = vec!["wheel_l".to_owned(), "wheel_r".to_owned()];
    let omega = [AngularVelocity::new(2.0), AngularVelocity::new(2.0)];
    let derate = [Ratio::new(1.0), Ratio::new(1.0)];

    // 1. Positive control: eps=1e-3 converges and passes CBF + Galois shield
    let ok_rep = morph_and_guard_policy(
        &a,
        &b,
        &cost,
        MorphPolicyConfig {
            eps: 1e-3,
            max_iters: 32,
            marginal_tol: 1e-6,
        },
        None,
        &basis,
        CbfBarrierState {
            h_current: 0.5,
            h_predicted: 0.45,
            alpha: 0.2, // requires >= 0.40
        },
        &motors,
        &names,
        &omega,
        &derate,
        10,
    )
    .expect("certified morph");
    assert!(matches!(
        ok_rep.decision,
        ShieldedMorphDecision::CertifiedMorph { .. }
    ));
    assert_eq!(ok_rep.authorization, NoAuthorization::VALUE);
    assert_eq!(ok_rep.reality_line, "reality: no-claim");
    assert!(
        ok_rep
            .authorization_json()
            .contains("\"execution_authorized\":false")
    );
    // Expected weighted blend: 0.3 * 1.0 + 0.7 * 2.0 = 1.7 N*m
    assert!((ok_rep.checked_cmd.inner().torques_nm[0] - 1.7).abs() < 1e-4);

    // 2. Negative control: K=1 budget exhaustion triggers fail-closed cbf-safe-stop-fallback
    let k1_rep = morph_and_guard_policy(
        &a,
        &b,
        &cost,
        MorphPolicyConfig {
            eps: 1e-3,
            max_iters: 1,
            marginal_tol: 1e-12,
        },
        None,
        &basis,
        CbfBarrierState {
            h_current: 0.5,
            h_predicted: 0.5,
            alpha: 0.2,
        },
        &motors,
        &names,
        &omega,
        &derate,
        11,
    )
    .expect("safe stop fallback");
    match &k1_rep.decision {
        ShieldedMorphDecision::SafeStopFallback { reason, .. } => {
            assert!(reason.contains("cbf-safe-stop-fallback"));
        }
        ShieldedMorphDecision::CertifiedMorph { .. } => panic!("K=1 must fail closed"),
    }
    assert_eq!(k1_rep.checked_cmd.inner().torques_nm, vec![0.0, 0.0]);

    // 3. Negative control: discrete CBF violation forces safe-stop fallback even when Sinkhorn converges
    let cbf_fail = morph_and_guard_policy(
        &a,
        &b,
        &cost,
        MorphPolicyConfig::default(),
        None,
        &basis,
        CbfBarrierState {
            h_current: 0.5,
            h_predicted: 0.1, // < (1 - 0.2)*0.5 = 0.40!
            alpha: 0.2,
        },
        &motors,
        &names,
        &omega,
        &derate,
        12,
    )
    .expect("cbf fallback");
    match &cbf_fail.decision {
        ShieldedMorphDecision::SafeStopFallback { reason, .. } => {
            assert!(
                reason.contains("barrier violated"),
                "expected discrete CBF barrier violation after Sinkhorn convergence, got: {reason}"
            );
        }
        ShieldedMorphDecision::CertifiedMorph { .. } => {
            panic!("CBF barrier violation must trigger SafeStopFallback");
        }
    }
    assert_eq!(cbf_fail.checked_cmd.inner().torques_nm, vec![0.0, 0.0]);

    // 4. Negative control: mismatched target_action_basis length or NaN entry must fail closed
    for bad_basis in [
        vec![Torque::new(1.0)],
        vec![Torque::new(1.0), Torque::new(f64::NAN)],
    ] {
        let bad_rep = morph_and_guard_policy(
            &a,
            &b,
            &cost,
            MorphPolicyConfig::default(),
            None,
            &bad_basis,
            CbfBarrierState {
                h_current: 0.5,
                h_predicted: 0.45,
                alpha: 0.2,
            },
            &motors,
            &names,
            &omega,
            &derate,
            13,
        )
        .expect("bad basis fallback");
        match &bad_rep.decision {
            ShieldedMorphDecision::SafeStopFallback { reason, .. } => {
                assert!(
                    reason.contains("target_action_basis"),
                    "expected target_action_basis fallback reason, got: {reason}"
                );
            }
            ShieldedMorphDecision::CertifiedMorph { .. } => {
                panic!("mismatched or non-finite target_action_basis must fail closed");
            }
        }
        assert_eq!(bad_rep.checked_cmd.inner().torques_nm, vec![0.0, 0.0]);
    }
}
