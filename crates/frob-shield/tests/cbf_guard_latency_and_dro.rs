#![forbid(unsafe_code)]

//! Runtime SOS/CBF evaluation latency, exact-rational DSOS `L D L^T` PSD certification,
//! Wasserstein DRO / `CVaR_0.95` tightening, and negative-control fallback tests (`RCB-15`).

use std::hint::black_box;
use std::time::Instant;

use frob_core::proof::Ratio;
use frob_core::qty::Energy;
use frob_shield::{
    ExactRationalGram, FenergyRecord, SosBarrierRuntime, SosCbfTickAction, SosError,
    WassersteinDroBudget, evaluate_sos_cbf_tick, synthesize_dsos_barrier, verify_gram_psd_exact,
};

#[test]
fn dsos_exact_psd_cbf_dro_projection_and_negative_controls_pass() {
    // 1. Offline exact-rational DSOS Gram matrix synthesis & LDL^T PSD verification
    let diag = [
        Ratio::new(4, 1).expect("4"),
        Ratio::new(3, 1).expect("3"),
        Ratio::new(2, 1).expect("2"),
    ];
    let off = [(0, 1, Ratio::new(-1, 2).expect("-1/2"))];
    let gram = synthesize_dsos_barrier(&diag, &off).expect("DSOS synthesis");
    let pivots = verify_gram_psd_exact(&gram).expect("exact LDL^T PSD");
    assert_eq!(pivots.len(), 3);
    assert!(pivots.iter().all(|p| p.numer() > 0));

    // Negative control 1: tampering 1 diagonal pivot negative MUST fail verify_gram_psd_exact
    let mut bad_gram = ExactRationalGram {
        dim: gram.dim,
        entries: gram.entries.clone(),
    };
    bad_gram.entries[4] = Ratio::new(-1, 10).expect("-1/10");
    assert!(matches!(
        verify_gram_psd_exact(&bad_gram).expect_err("negative pivot must fail PSD"),
        SosError::NonPsdPivot { pivot_index: 1 }
    ));

    // 2. Compile O(d^2) runtime evaluator & Wasserstein DRO / CVaR_0.95 envelope
    let runtime = SosBarrierRuntime::compile_certified(&gram, 2.0).expect("compile runtime");
    let dro = WassersteinDroBudget {
        wasserstein_eps: 0.15,
        cvar_alpha: 0.95,
        loss_budget: 0.50,
        min_update_period_s: 1.0,
    };
    // Exact W1-DRO CVaR duality at alpha = 0.95: CVaR_0.95 + (eps * L) / (1 - alpha)
    // For eps = 0.15, L = 1.0: 0.25 + 0.15 / 0.05 = 3.25 > 0.50 (must NOT certify within budget).
    let w1_bound = dro.dro_cvar_upper_bound(&[0.05, 0.10, 0.12, 0.20, 0.25], 1.0);
    assert!(
        (w1_bound - 3.25).abs() < 1e-12,
        "exact W1-DRO CVaR_0.95 bound must be 3.25, got {w1_bound}"
    );
    assert!(!dro.within_budget(&[0.05, 0.10, 0.12, 0.20, 0.25], 1.0));

    // At eps = 0.01, penalty = 0.01 / 0.05 = 0.20: 0.25 + 0.20 = 0.45 <= 0.50 (passes),
    // while [0.10, 0.20, 0.60, 0.80] yields 0.80 + 0.20 = 1.00 > 0.50 (fails).
    let dro_tight = WassersteinDroBudget {
        wasserstein_eps: 0.01,
        ..dro
    };
    assert!(dro_tight.within_budget(&[0.05, 0.10, 0.12, 0.20, 0.25], 1.0));
    assert!(!dro_tight.within_budget(&[0.10, 0.20, 0.60, 0.80], 1.0));

    // 3. +25% payload perturbation causes early CBF-QP projection BEFORE static torque saturation
    let z_safe = [0.5, 0.2, 0.1];
    let act_proj = evaluate_sos_cbf_tick(&runtime, &dro, &z_safe, 0.5, -5.0, 2.0, 0.0, 10.0);
    match act_proj {
        SosCbfTickAction::CbfProjected {
            torque_nm,
            barrier_value,
        } => {
            assert!(barrier_value > 0.0);
            assert!(torque_nm > 0.0 && torque_nm < 10.0);
        }
        other => panic!("expected CbfProjected under tip-over drift, got {other:?}"),
    }

    // 4. Negative control 2: forcing B_dro < 0 triggers deterministic static-clamp-fallback
    let act_fallback =
        evaluate_sos_cbf_tick(&runtime, &dro, &[0.0, 0.0, 0.0], 1.0, 0.0, 1.0, 3.0, 10.0);
    match act_fallback {
        SosCbfTickAction::StaticClampFallback {
            mode,
            torque_nm,
            barrier_value,
        } => {
            assert_eq!(mode, "static-clamp-fallback");
            assert_eq!(torque_nm, 0.0);
            assert!(barrier_value < 0.0);
        }
        other => panic!("expected StaticClampFallback for B_dro < 0, got {other:?}"),
    }

    // 5. Runtime evaluation hot-loop latency smoke (10,000 ticks, zero heap allocations)
    let start = Instant::now();
    let mut acc = 0.0;
    for _ in 0..10_000usize {
        match evaluate_sos_cbf_tick(
            black_box(&runtime),
            black_box(&dro),
            black_box(&z_safe),
            0.5,
            0.5,
            1.0,
            1.0,
            10.0,
        ) {
            SosCbfTickAction::Nominal { torque_nm, .. }
            | SosCbfTickAction::CbfProjected { torque_nm, .. }
            | SosCbfTickAction::StaticClampFallback { torque_nm, .. } => acc += torque_nm,
        }
    }
    let elapsed_ns = start.elapsed().as_nanos();
    assert!(acc.is_finite());
    // Generous debug-build ceiling (10 us/tick; release builds run < 30 ns/tick)
    assert!(elapsed_ns / 10_000 < 10_000);

    // 6. .fenergy (frob.energy/1) record balance verification (GATE-CHRON-03)
    let fenergy = FenergyRecord::from_balance(
        100,
        Energy::new(1.25),
        Energy::new(0.75),
        Energy::new(2.50),
        Energy::new(0.50),
        0.42,
    );
    assert!(fenergy.closes_within(Energy::new(1e-12)));
    assert!(!fenergy.closes_within(Energy::new(-1.0)));
}

#[test]
fn dro_and_sos_cbf_fail_closed_on_nan_losses_bad_basis_and_clamp_infeasibility() {
    let diag = [
        Ratio::new(4, 1).expect("4"),
        Ratio::new(3, 1).expect("3"),
        Ratio::new(2, 1).expect("2"),
    ];
    let gram = synthesize_dsos_barrier(&diag, &[]).expect("DSOS synthesis");
    let runtime = SosBarrierRuntime::compile_certified(&gram, 2.0).expect("compile runtime");
    let dro = WassersteinDroBudget {
        wasserstein_eps: 0.15,
        cvar_alpha: 0.95,
        loss_budget: 0.50,
        min_update_period_s: 1.0,
    };

    // Non-finite tail losses must NEVER be silently filtered out as within budget.
    assert!(
        dro.dro_cvar_upper_bound(&[0.05, f64::NAN, 0.10], 1.0)
            .is_infinite()
    );
    assert!(!dro.within_budget(&[0.05, f64::NAN, 0.10], 1.0));
    assert!(!dro.within_budget(&[0.05, f64::INFINITY], 1.0));

    // NaN wasserstein_eps must fail closed (never collapse to 0.0 tightening).
    let bad_dro = WassersteinDroBudget {
        wasserstein_eps: f64::NAN,
        ..dro
    };
    assert!(matches!(
        evaluate_sos_cbf_tick(&runtime, &bad_dro, &[0.5, 0.2, 0.1], 0.5, 1.0, 1.0, 0.0, 10.0),
        SosCbfTickAction::StaticClampFallback { torque_nm, .. } if torque_nm == 0.0
    ));

    // Mismatched basis dimension or NaN lf_b / u_nom must trigger StaticClampFallback.
    assert!(matches!(
        evaluate_sos_cbf_tick(&runtime, &dro, &[0.5, 0.2], 0.5, 1.0, 1.0, 0.0, 10.0),
        SosCbfTickAction::StaticClampFallback { torque_nm, .. } if torque_nm == 0.0
    ));
    assert!(matches!(
        evaluate_sos_cbf_tick(&runtime, &dro, &[0.5, 0.2, 0.1], 0.5, f64::NAN, 1.0, 0.0, 10.0),
        SosCbfTickAction::StaticClampFallback { torque_nm, .. } if torque_nm == 0.0
    ));

    // When actuator clamp is too small to satisfy the barrier invariant, CBF-QP must fail closed.
    assert!(matches!(
        evaluate_sos_cbf_tick(&runtime, &dro, &[0.5, 0.2, 0.1], 0.5, -50.0, 1.0, 0.0, 1.0),
        SosCbfTickAction::StaticClampFallback { torque_nm, .. } if torque_nm == 0.0
    ));

    // Huge nominal torque (|u_nom| >> clamp) must NOT suffer catastrophic cancellation during
    // 1D CBF-QP boundary projection when a valid safe torque lies inside [-clamp, clamp].
    let act_huge_nom = evaluate_sos_cbf_tick(
        &runtime,
        &dro,
        &[0.5, 0.2, 0.1],
        0.5,
        -5.0,
        -1.0,
        1.0e20,
        10.0,
    );
    match act_huge_nom {
        SosCbfTickAction::CbfProjected {
            torque_nm,
            barrier_value,
        } => {
            assert!(barrier_value > 0.0);
            assert!(torque_nm.is_finite() && torque_nm.abs() <= 10.0);
            assert!(-5.0 - torque_nm + runtime.gamma * barrier_value >= -1e-12);
        }
        other => panic!("expected CbfProjected for huge u_nom without cancellation, got {other:?}"),
    }

    // Direct eval_quadratic with mismatched basis length must fail closed to NaN (never return 0.0 on empty slice).
    assert!(runtime.eval_quadratic(&[]).is_nan());
    assert!(runtime.eval_quadratic(&[0.5, 0.2]).is_nan());

    // Malformed SosBarrierRuntime with truncated gram_f64 or dim == 0 must fail closed to NaN
    // and StaticClampFallback instead of panicking out-of-bounds inside the 1 kHz control tick.
    let truncated_runtime = SosBarrierRuntime {
        dim: 3,
        gram_f64: vec![1.0; 4],
        gamma: 2.0,
    };
    assert!(truncated_runtime.eval_quadratic(&[0.5, 0.2, 0.1]).is_nan());
    assert!(matches!(
        evaluate_sos_cbf_tick(&truncated_runtime, &dro, &[0.5, 0.2, 0.1], 0.5, 1.0, 1.0, 0.0, 10.0),
        SosCbfTickAction::StaticClampFallback { torque_nm, .. } if torque_nm == 0.0
    ));
    let zero_dim_runtime = SosBarrierRuntime {
        dim: 0,
        gram_f64: vec![],
        gamma: 2.0,
    };
    assert!(zero_dim_runtime.eval_quadratic(&[]).is_nan());

    // Discrete CBF state whose resulting margin overflows f64 must fail closed (never emit +inf cbf_margin).
    let overflow_cbf = frob_shield::CbfBarrierState {
        h_current: -1.5e308,
        h_predicted: 1.5e308,
        alpha: 0.25,
    };
    assert!(!overflow_cbf.is_safe());

    // Conflicting duplicate off-diagonal couplings in synthesize_dsos_barrier must be rejected as NonSymmetric.
    let dup_off = [
        (0, 1, Ratio::new(-1, 4).expect("-1/4")),
        (1, 0, Ratio::new(1, 4).expect("1/4")),
    ];
    assert!(matches!(
        synthesize_dsos_barrier(&diag, &dup_off),
        Err(SosError::NonSymmetric { .. })
    ));

    // Exact Rockafellar-Uryasev empirical CVaR_0.5 on [0, 0, 100]: upper 1.5 samples -> (100 + 0.5*0)/1.5 = 66.6667
    // (previously underestimated as 50.0 by averaging sorted[floor(n*alpha)..]).
    let dro_half = WassersteinDroBudget {
        wasserstein_eps: 0.0,
        cvar_alpha: 0.5,
        loss_budget: 60.0,
        min_update_period_s: 1.0,
    };
    let cvar_half = dro_half.dro_cvar_upper_bound(&[0.0, 0.0, 100.0], 1.0);
    assert!(
        (cvar_half - (200.0 / 3.0)).abs() < 1e-12,
        "exact CVaR_0.5 must be 200/3, got {cvar_half}"
    );
    assert!(!dro_half.within_budget(&[0.0, 0.0, 100.0], 1.0));

    // Empty loss samples must fail closed (+inf), never certify within_budget with 0 observations.
    assert!(dro_half.dro_cvar_upper_bound(&[], 1.0).is_infinite());
    assert!(!dro_half.within_budget(&[], 1.0));
}
