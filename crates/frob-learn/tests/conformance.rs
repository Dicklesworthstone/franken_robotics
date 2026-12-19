#![forbid(unsafe_code)]

//! Contract conformance & GAE/MLP policy oracle tests for `frob-learn` (`RCB-08`, `N34-08`).

use std::fs;
use std::path::PathBuf;

use frob_control::PdGains;
use frob_core::testkit::l6_l7::{assert_no_bare_float, public_signatures};
use frob_learn::{
    GaeConfig, GaeError, LinearPolicy, MlpPolicy, PolicyError, RolloutBuffer, Transition,
    compute_gae,
};
use frob_spec::VerdictKind;

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn contract_sections_l6_and_gae_policy_oracles_pass() {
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

    // 1. Exact closed-form discounted return check (lambda=1, V=0) across an episode boundary
    let mut buf = RolloutBuffer::with_capacity(4);
    buf.push(Transition {
        tick: 0,
        obs: vec![0.1, 0.2],
        action: vec![0.5],
        reward: 1.0,
        value_estimate: 0.0,
        done: false,
        task_verdict: VerdictKind::Pass,
    });
    buf.push(Transition {
        tick: 1,
        obs: vec![0.2, 0.1],
        action: vec![0.4],
        reward: 2.0,
        value_estimate: 0.0,
        done: true, // episode boundary!
        task_verdict: VerdictKind::Pass,
    });
    buf.push(Transition {
        tick: 2,
        obs: vec![0.0, 0.0],
        action: vec![0.0],
        reward: 10.0,
        value_estimate: 0.0,
        done: true,
        task_verdict: VerdictKind::Fail,
    });
    assert_eq!(buf.episode_count(), 2);
    assert_eq!(buf.pass_verdict_count(), 2);

    let gae = compute_gae(
        &buf,
        GaeConfig {
            gamma: 0.5,
            lambda: 1.0,
            bootstrap_value: 999.0, // ignored because last step has done=true
        },
    )
    .expect("gae");
    // Step 0 return = 1.0 + 0.5 * 2.0 = 2.0 (does NOT leak step 2's 10.0 across done=true!)
    assert!((gae.returns[0] - 2.0).abs() < 1e-12);
    assert!((gae.returns[1] - 2.0).abs() < 1e-12);
    assert!((gae.returns[2] - 10.0).abs() < 1e-12);

    // 2. 2-layer tanh MLP policy forward + bounded torque proposal
    let mlp = MlpPolicy::new(
        2,
        2,
        1,
        vec![1.0, 0.0, 0.0, 1.0],
        vec![0.0, 0.0],
        vec![0.5, 0.5],
        vec![0.0],
        2.0,
        true,
    )
    .expect("mlp");
    let proposed = mlp.propose_torques(&[1.0, -1.0], 7).expect("propose");
    assert_eq!(proposed.inner().tick, 7);
    assert!(proposed.inner().torques_nm[0].abs() <= 2.0);
    assert!(proposed.inner().torques_nm[0].abs() < 1e-12); // symmetric cancellation

    // 3. Linear PD policy matches exact PdGains
    let lin = LinearPolicy::from_pd_gains(&[PdGains { kp: 10.0, kd: 2.0 }]).expect("lin");
    let lin_prop = lin.propose_torques(&[0.5, -0.25], 3).expect("lin prop");
    assert!((lin_prop.inner().torques_nm[0] - 4.5).abs() < 1e-12);
}

#[test]
fn gae_rejects_overflowing_trajectory_instead_of_silently_zeroing_normalized_advantages() {
    let mut buf = RolloutBuffer::with_capacity(2);
    buf.push(Transition {
        tick: 0,
        obs: vec![0.0],
        action: vec![0.0],
        reward: 1e308,
        value_estimate: 0.0,
        done: false,
        task_verdict: VerdictKind::Pass,
    });
    buf.push(Transition {
        tick: 1,
        obs: vec![0.0],
        action: vec![0.0],
        reward: 1e308,
        value_estimate: 0.0,
        done: true,
        task_verdict: VerdictKind::Pass,
    });
    let err = compute_gae(
        &buf,
        GaeConfig {
            gamma: 1.0,
            lambda: 1.0,
            bootstrap_value: 0.0,
        },
    )
    .expect_err("overflowing GAE accumulation must fail closed");
    assert_eq!(err, GaeError::NonFiniteTrajectory);
}

#[test]
fn gae_normalizes_large_finite_advantages_and_mlp_forward_validates_mutated_fields() {
    let mut buf = RolloutBuffer::with_capacity(2);
    buf.push(Transition {
        tick: 0,
        obs: vec![0.0],
        action: vec![0.0],
        reward: 1e200,
        value_estimate: 0.0,
        done: true,
        task_verdict: VerdictKind::Pass,
    });
    buf.push(Transition {
        tick: 1,
        obs: vec![0.0],
        action: vec![0.0],
        reward: -1e200,
        value_estimate: 0.0,
        done: true,
        task_verdict: VerdictKind::Pass,
    });
    let gae = compute_gae(&buf, GaeConfig::default()).expect("large finite GAE");
    assert!((gae.normalized_advantages[0] - 1.0).abs() < 1e-12);
    assert!((gae.normalized_advantages[1] + 1.0).abs() < 1e-12);

    let mut mlp = MlpPolicy::new(
        2,
        2,
        1,
        vec![1.0, 0.0, 0.0, 1.0],
        vec![0.0, 0.0],
        vec![0.5, 0.5],
        vec![0.0],
        2.0,
        true,
    )
    .expect("mlp");
    mlp.w1.pop();
    assert!(matches!(
        mlp.forward(&[1.0, 2.0]),
        Err(PolicyError::DimensionMismatch {
            expected: 4,
            observed: 3
        })
    ));
}
