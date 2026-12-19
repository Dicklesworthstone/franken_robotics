#![forbid(unsafe_code)]

//! Owned integration & negative-control test suite for `RCB-18` AC3 (`frob-arena`):
//! Online Alpha-Investing FDR wealth `<= q` across a 100-null-gate stream +
//! deterministic Bonferroni–Holm batch fallback.

use frob_arena::study::alpha_fdr::{AlphaInvestingController, bonferroni_holm_fallback};

#[test]
fn alpha_investing_controls_fdr_across_100_null_gates_and_supports_bonferroni_holm_fallback() {
    let q = 0.05;
    let mut ctrl = AlphaInvestingController::new(q).expect("init alpha investing");

    // 100-null-gate stream with uniform-spaced null p-values (none below conservative spend)
    for i in 1..=100usize {
        let p = (i as f64) / 101.0;
        let dec = ctrl.test_pvalue(p).expect("test p-value");
        assert!(dec.wealth_after >= 0.0);
    }
    assert_eq!(ctrl.tests_seen(), 100);
    let emp_fdr = (ctrl.rejections() as f64) / 100.0;
    assert!(
        emp_fdr <= q,
        "100-null-gate empirical FDR {emp_fdr} exceeded q={q}"
    );

    // Genuine signals (very small p-values) are rejected and replenish wealth
    let mut sig_ctrl = AlphaInvestingController::new(0.05).expect("sig");
    let before = sig_ctrl.wealth();
    let d1 = sig_ctrl.test_pvalue(1e-6).expect("strong signal");
    assert!(d1.rejected);
    assert!(d1.wealth_after > before);

    // Deterministic Bonferroni–Holm fallback
    let bh = bonferroni_holm_fallback(&[0.001, 0.01, 0.25, 0.80], 0.05).expect("bh");
    assert_eq!(bh, vec![true, true, false, false]);

    // When wealth drops below the exhaustion floor, ctrl.wealth() agrees with decision.wealth_after == 0.0
    let mut drain = AlphaInvestingController::new(1e-12).expect("tiny q");
    let dec = drain.test_pvalue(0.5).expect("exhausted decision");
    assert!(dec.exhausted_fallback);
    assert_eq!(dec.wealth_after, 0.0);
    assert_eq!(drain.wealth(), 0.0);
    assert!(drain.exhausted_fallback_active());
}
