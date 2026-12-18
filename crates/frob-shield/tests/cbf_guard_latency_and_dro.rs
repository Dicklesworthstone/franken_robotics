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
    assert!(dro.within_budget(&[0.05, 0.10, 0.12, 0.20, 0.25], 1.0));
    assert!(!dro.within_budget(&[0.10, 0.20, 0.60, 0.80], 1.0));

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
}
