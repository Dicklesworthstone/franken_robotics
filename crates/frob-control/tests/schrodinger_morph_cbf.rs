#![forbid(unsafe_code)]

//! Owned integration tests for `frob-control` log-domain Sinkhorn-Knopp Schrödinger-Bridge
//! safe policy morphing (`RCB-19`, Lever M18).

use frob_control::{MorphOutcome, MorphPolicyConfig, log_sinkhorn_morph};

#[test]
fn log_domain_sinkhorn_converges_without_nan_at_eps_1e3_and_falls_back_on_k1() {
    let a = [0.25, 0.35, 0.40];
    let b = [0.50, 0.30, 0.20];
    // Non-trivial quadratic cost matrix between 3 action primitives
    let cost = [
        0.00, 0.04, 0.16, //
        0.04, 0.00, 0.04, //
        0.16, 0.04, 0.00,
    ];

    // 1. At eps = 1e-3 (where exp(-0.16 / 1e-3) = exp(-160) ~ 3e-70 would destroy naive scaling at harder costs),
    // log-domain Sinkhorn converges cleanly within K <= 32 with zero NaNs and exact marginals!
    let cfg = MorphPolicyConfig {
        eps: 1e-3,
        max_iters: 32,
        marginal_tol: 1e-5,
    };
    let out = log_sinkhorn_morph(&a, &b, &cost, cfg, None);
    let (dual_f, dual_g) = match out {
        MorphOutcome::Converged {
            plan,
            iterations,
            marginal_error,
            dual_f,
            dual_g,
            ..
        } => {
            assert!(iterations <= 32);
            assert!(marginal_error <= 1e-5);
            assert!(plan.iter().all(|v| v.is_finite() && *v >= 0.0));
            let total: f64 = plan.iter().sum();
            assert!((total - 1.0).abs() < 1e-5);
            (dual_f, dual_g)
        }
        MorphOutcome::CbfSafeStopFallback { reason, .. } => {
            panic!("expected convergence at eps=1e-3, got fallback: {reason}");
        }
    };

    // 2. Warm start converges in 1 iteration!
    let warm = log_sinkhorn_morph(&a, &b, &cost, cfg, Some((&dual_f, &dual_g)));
    assert!(matches!(
        warm,
        MorphOutcome::Converged { iterations: 1, .. }
    ));

    // 3. Negative control: tight K = 1 cap on un-warmstarted harder cost triggers cbf-safe-stop-fallback
    let hard_cost = [
        0.0, 2.0, 5.0, //
        1.0, 0.0, 3.0, //
        4.0, 1.5, 0.0,
    ];
    let k1_cfg = MorphPolicyConfig {
        eps: 1e-3,
        max_iters: 1,
        marginal_tol: 1e-9,
    };
    let fallback = log_sinkhorn_morph(&a, &b, &hard_cost, k1_cfg, None);
    match fallback {
        MorphOutcome::CbfSafeStopFallback { reason, .. } => {
            assert!(reason.contains("cbf-safe-stop-fallback"));
        }
        MorphOutcome::Converged { .. } => {
            panic!("K=1 cap on hard transport cost must trigger cbf-safe-stop-fallback");
        }
    }
}

#[test]
fn log_domain_sinkhorn_fails_closed_on_marginal_sum_overflow_and_invalid_tolerance() {
    let cost = [0.0, 1.0, 1.0, 0.0];
    let cfg = MorphPolicyConfig::default();

    // Huge finite marginals whose sum overflows to +inf must NEVER falsely converge to an
    // all-zero transport plan with -inf dual potentials.
    let huge = [1.0e308, 1.0e308];
    assert!(matches!(
        log_sinkhorn_morph(&huge, &huge, &cost, cfg, None),
        MorphOutcome::CbfSafeStopFallback { .. }
    ));

    // Non-finite or negative marginal_tol must fail closed.
    let inf_tol_cfg = MorphPolicyConfig {
        marginal_tol: f64::INFINITY,
        ..cfg
    };
    assert!(matches!(
        log_sinkhorn_morph(&[0.5, 0.5], &[0.5, 0.5], &cost, inf_tol_cfg, None),
        MorphOutcome::CbfSafeStopFallback { .. }
    ));
    let neg_tol_cfg = MorphPolicyConfig {
        marginal_tol: -1e-6,
        ..cfg
    };
    assert!(matches!(
        log_sinkhorn_morph(&[0.5, 0.5], &[0.5, 0.5], &cost, neg_tol_cfg, None),
        MorphOutcome::CbfSafeStopFallback { .. }
    ));
}
