#![forbid(unsafe_code)]

//! Owned integration tests for `frob-control` log-domain Sinkhorn-Knopp Schrödinger-Bridge
//! safe policy morphing (`RCB-19`, Lever M18).

use frob_control::{MorphOutcome, MorphPolicyConfig, log_sinkhorn_morph};

#[test]
fn log_domain_sinkhorn_converges_without_nan_at_eps_1e3_and_falls_back_on_k1() {
    let a = [0.25, 0.35, 0.40];
    let b = [0.50, 0.30, 0.20];
    // Shifted quadratic cost matrix at eps = 1e-3: every entry satisfies C_ij / eps >= 1000
    // so naive scaling exp(-C / eps) = exp(-1000) underflows IEEE-754 f64 to 0.0 (0/0 = NaN),
    // whereas log-domain Sinkhorn is shift-invariant (spread Delta C / eps = 4) and converges
    // cleanly within K <= 32 (17 iterations, err ~ 5.06e-6 <= 1e-5).
    let cost = [
        1.000, 1.001, 1.004, //
        1.001, 1.000, 1.001, //
        1.004, 1.001, 1.000,
    ];

    // 1. At eps = 1e-3, log-domain Sinkhorn converges cleanly within K <= 32 with zero NaNs!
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

    // 3. Stiff unshifted quadratic kernel (C_max / eps = 160) requires 97 plain Sinkhorn sweeps:
    // under the hard K = 32 cap it must fail closed with finite marginal_error (zero NaNs), and
    // under K = 128 it converges cleanly with finite plan and zero NaNs.
    let stiff_cost = [
        0.00, 0.04, 0.16, //
        0.04, 0.00, 0.04, //
        0.16, 0.04, 0.00,
    ];
    match log_sinkhorn_morph(&a, &b, &stiff_cost, cfg, None) {
        MorphOutcome::CbfSafeStopFallback {
            reason,
            iterations,
            marginal_error,
        } => {
            assert!(reason.contains("cbf-safe-stop-fallback"));
            assert_eq!(iterations, 32);
            assert!(marginal_error.is_finite() && marginal_error > cfg.marginal_tol);
        }
        MorphOutcome::Converged { .. } => {
            panic!("stiff C/eps=160 kernel must exhaust K=32 and fail closed");
        }
    }
    let stiff_converged = log_sinkhorn_morph(
        &a,
        &b,
        &stiff_cost,
        MorphPolicyConfig {
            max_iters: 128,
            ..cfg
        },
        None,
    );
    match stiff_converged {
        MorphOutcome::Converged {
            plan,
            marginal_error,
            ..
        } => {
            assert!(marginal_error <= 1e-5);
            assert!(plan.iter().all(|v| v.is_finite() && *v >= 0.0));
        }
        MorphOutcome::CbfSafeStopFallback { reason, .. } => {
            panic!("stiff C/eps=160 kernel should converge within K=128 without NaNs: {reason}");
        }
    }

    // 4. Negative control: tight K = 1 cap on un-warmstarted harder cost triggers cbf-safe-stop-fallback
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

#[test]
fn log_domain_sinkhorn_is_shift_invariant_under_large_cost_and_warm_start_offsets() {
    let a = [0.25, 0.35, 0.40];
    let b = [0.50, 0.30, 0.20];
    // Use exact dyadic cost entries with offset 2^36 so `(c + offset) - offset == c` is exact
    // in IEEE-754 f64 while unshifted `(f + g - C) / eps` loses >10 digits and fails to converge.
    let d1 = 1.0 / 1024.0;
    let d4 = 4.0 / 1024.0;
    let base_cost = [
        0.0, d1, d4, //
        d1, 0.0, d1, //
        d4, d1, 0.0,
    ];
    let offset = (1u64 << 36) as f64;
    let shifted_cost: Vec<f64> = base_cost.iter().map(|&c| c + offset).collect();
    let cfg = MorphPolicyConfig {
        eps: 1e-3,
        max_iters: 32,
        marginal_tol: 1e-5,
    };

    let (base_plan, dual_f, dual_g) = match log_sinkhorn_morph(&a, &b, &base_cost, cfg, None) {
        MorphOutcome::Converged {
            plan,
            dual_f,
            dual_g,
            ..
        } => (plan, dual_f, dual_g),
        MorphOutcome::CbfSafeStopFallback { reason, .. } => {
            panic!("base cost should converge: {reason}");
        }
    };
    match log_sinkhorn_morph(&a, &b, &shifted_cost, cfg, None) {
        MorphOutcome::Converged {
            plan,
            marginal_error,
            ..
        } => {
            assert!(marginal_error <= 1e-5);
            for (p0, p1) in base_plan.iter().zip(plan.iter()) {
                assert!(
                    (p0 - p1).abs() < 1e-12,
                    "large constant cost shift must preserve transport plan exactly: {p0} vs {p1}"
                );
            }
        }
        MorphOutcome::CbfSafeStopFallback { reason, .. } => {
            panic!("large constant cost shift must not suffer cancellation fallback: {reason}");
        }
    }

    // Dual potentials shifted by (+S, -S) represent the identical transport coupling and
    // must still warm-start cleanly without cancellation (1 iteration at 1e8; <= 4 at 1e9,
    // where uncentered Sinkhorn fails to converge within K=32).
    let shifted_f_8: Vec<f64> = dual_f.iter().map(|&v| v + 1.0e8).collect();
    let shifted_g_8: Vec<f64> = dual_g.iter().map(|&v| v - 1.0e8).collect();
    let warm_8 = log_sinkhorn_morph(
        &a,
        &b,
        &shifted_cost,
        cfg,
        Some((&shifted_f_8, &shifted_g_8)),
    );
    assert!(matches!(
        warm_8,
        MorphOutcome::Converged { iterations: 1, .. }
    ));

    let shifted_f_9: Vec<f64> = dual_f.iter().map(|&v| v + 1.0e9).collect();
    let shifted_g_9: Vec<f64> = dual_g.iter().map(|&v| v - 1.0e9).collect();
    match log_sinkhorn_morph(
        &a,
        &b,
        &shifted_cost,
        cfg,
        Some((&shifted_f_9, &shifted_g_9)),
    ) {
        MorphOutcome::Converged {
            iterations,
            marginal_error,
            ..
        } => {
            assert!(
                iterations <= 4,
                "expected fast warm start, got {iterations}"
            );
            assert!(marginal_error <= 1e-5);
        }
        MorphOutcome::CbfSafeStopFallback { reason, .. } => {
            panic!("shifted warm start at 1e9 should converge cleanly: {reason}");
        }
    }
}
