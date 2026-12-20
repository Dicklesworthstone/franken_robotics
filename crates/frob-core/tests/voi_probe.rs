#![deny(unsafe_code)]

//! Integration tests for `RCB-14` Bayesian `VOI(E) / c(E)` probe ranker and
//! deterministic `minimax-regret-fallback` (`crates/frob-core/src/voi_probe.rs`).

use frob_core::voi_probe::{ProbeCandidate, VoiBudget, VoiMode, rank_probes};

#[test]
fn exact_bayes_voi_matches_closed_form_two_state_probe() {
    // 2 equiprobable friction states: {low_mu, high_mu}
    // Action 0 (fast): utility [-10, +10] -> prior EV = 0
    // Action 1 (safe): utility [ +2,  +2] -> prior EV = +2 (best prior = +2)
    // Perfect probe separating states:
    //   bucket 0 (low_mu, p=0.5): choose safe (+2) -> 0.5 * 2 = 1.0
    //   bucket 1 (high_mu, p=0.5): choose fast (+10) -> 0.5 * 10 = 5.0
    //   posterior EV = 6.0 => exact VOI = 6.0 - 2.0 = 4.0!
    let prior = [0.5, 0.5];
    let utilities = [vec![-10.0, 10.0], vec![2.0, 2.0]];
    let probes = [
        ProbeCandidate {
            probe_id: "measure_real_mu".to_owned(),
            command: "frob ground identify --surface tile".to_owned(),
            cost_s: 2.0,
            particle_obs_buckets: vec![0, 1],
        },
        ProbeCandidate {
            probe_id: "uninformative_probe".to_owned(),
            command: "frob doctor".to_owned(),
            cost_s: 0.5,
            particle_obs_buckets: vec![0, 0],
        },
    ];

    let report = rank_probes(&prior, &utilities, &probes, VoiBudget::default());
    assert_eq!(report.voi_mode, VoiMode::ExactBayesQuadrature);
    assert!((report.prior_best_utility - 2.0).abs() <= 1e-12);
    assert_eq!(report.ranked[0].probe_id, "measure_real_mu");
    assert!((report.ranked[0].voi - 4.0).abs() <= 1e-12);
    assert!((report.ranked[0].voi_per_cost - 2.0).abs() <= 1e-12);
    assert_eq!(report.ranked[1].probe_id, "uninformative_probe");
    assert!(report.ranked[1].voi.abs() <= 1e-12);
}

#[test]
fn particle_budget_overflow_triggers_minimax_regret_fallback() {
    // 300 particles > default cap 256 -> deterministic fallback!
    let prior = [1.0; 300];
    let utilities = [vec![1.0; 300], vec![-1.0; 300]];
    let probes = [ProbeCandidate {
        probe_id: "p1".to_owned(),
        command: "frob doctor".to_owned(),
        cost_s: 1.0,
        particle_obs_buckets: (0..300u32).collect(),
    }];

    let report = rank_probes(&prior, &utilities, &probes, VoiBudget::default());
    assert_eq!(report.voi_mode, VoiMode::MinimaxRegretFallback);
    assert!(
        report
            .fallback_reason
            .as_deref()
            .is_some_and(|r| r.contains("particle-budget-exceeded"))
    );
}

#[test]
fn extreme_utility_overflow_and_subnormal_cost_stay_strictly_finite() {
    // 1. Utilities whose prior EV (-0.5e308) and posterior EV (+1.5e308) are individually finite
    //    but whose VOI difference (+2.0e308) overflows f64 trigger deterministic finite fallback,
    //    exercising both `non-finite-voi-difference`, `compute_action_spread` overflow, and
    //    subnormal-cost clamping in `safe_ratio`.
    let prior = [1.0, 1.0, 1.0];
    let utilities = [
        vec![1.5e308, -1.5e308, -1.5e308],
        vec![-1.5e308, 1.5e308, -1.5e308],
        vec![-1.5e308, -1.5e308, 1.5e308],
    ];
    let probes = [ProbeCandidate {
        probe_id: "extreme_probe".to_owned(),
        command: "frob doctor".to_owned(),
        cost_s: 1.0e-320,
        particle_obs_buckets: vec![0, 1, 2],
    }];

    let report = rank_probes(&prior, &utilities, &probes, VoiBudget::default());
    assert_eq!(report.voi_mode, VoiMode::MinimaxRegretFallback);
    assert_eq!(
        report.fallback_reason.as_deref(),
        Some("non-finite-voi-difference")
    );
    assert!(report.ranked[0].voi.is_finite());
    assert!(report.ranked[0].voi_per_cost.is_finite());

    // 2. Large finite utilities whose VOI remains finite (+0.5e308) stay in exact Bayes
    //    quadrature while still keeping subnormal-cost `voi_per_cost` strictly finite.
    let finite_report = rank_probes(
        &[0.5, 0.5],
        &[vec![-1.0e308, 1.0e308], vec![0.0, 0.0]],
        &[ProbeCandidate {
            probe_id: "finite_extreme_probe".to_owned(),
            command: "frob doctor".to_owned(),
            cost_s: 1.0e-320,
            particle_obs_buckets: vec![0, 1],
        }],
        VoiBudget::default(),
    );
    assert_eq!(finite_report.voi_mode, VoiMode::ExactBayesQuadrature);
    assert!(finite_report.ranked[0].voi.is_finite());
    assert!(finite_report.ranked[0].voi > 0.0);
    assert!(finite_report.ranked[0].voi_per_cost.is_finite());
}
