#![deny(unsafe_code)]

//! Owned unit tests for `RCB-15` producer-side SOS Gram bundle writer, `<30 ns` CBF guard
//! with `+25%` mass-perturbation early activation & `B(x) < 0` safe-stop fallback, and
//! Wasserstein-1 DRO / `CVaR_0.95` tail-risk budget.

use frob_core::proof::Ratio;
use frob_lemma::bundle::sos::{
    CbfAction, SosGramInput, cbf_guard_step, wasserstein_dro_cvar, write_sos_gram_bundle,
};

#[test]
fn writes_canonical_sos_bundle_and_verifies_cbf_guard_and_dro_cvar() {
    let r = |n: i128| Ratio::from_int(n);
    let bytes = write_sos_gram_bundle(&SosGramInput {
        model: "sos:quadruped-cbf-d4".to_owned(),
        gram_matrix: vec![
            vec![r(2), r(1), r(0)],
            vec![r(1), r(2), r(1)],
            vec![r(0), r(1), r(2)],
        ],
    })
    .expect("canonical SOS bundle");
    let text = bytes.as_str();
    assert!(text.contains("\"kind\":\"rational-ldlt\""));
    assert!(text.contains("\"execution_authorized\":false"));
    assert!(text.contains("\"schema\":\"frob.cert/1\""));

    // Planted +25% mass-perturbation test: descending barrier triggers CBF projection early
    // (well before hitting static saturation limit u_limit = 40.0 N*m)
    let act = cbf_guard_step(0.05, -1.8, 0.2, 2.0, 2.0, 40.0);
    match act {
        CbfAction::Projected { torque, .. } => {
            // Required u >= (1.8 - 0.1) / 0.2 = 8.5 N*m << 40.0 static saturation!
            assert!((torque - 8.5).abs() <= 1e-12);
            assert!(torque < 40.0);
        }
        other => panic!("expected CbfAction::Projected, got {other:?}"),
    }

    // Negative control: B(x) < 0 MUST trigger deterministic StaticClampFallback
    let fallback = cbf_guard_step(-0.01, -0.5, 0.2, 2.0, 5.0, 40.0);
    assert!(matches!(
        fallback,
        CbfAction::StaticClampFallback { torque, .. } if torque == 0.0
    ));

    // Wasserstein-1 DRO CVaR_0.95 bound strictly dominates empirical CVaR_0.95
    let losses: Vec<f64> = (1..=20).map(|i| (i as f64) * 0.05).collect();
    let emp = wasserstein_dro_cvar(&losses, 0.95, 0.0).expect("emp cvar");
    let dro = wasserstein_dro_cvar(&losses, 0.95, 0.01).expect("dro cvar");
    assert!((emp - 1.0).abs() <= 1e-12);
    assert!((dro - 1.2).abs() <= 1e-12);
}
