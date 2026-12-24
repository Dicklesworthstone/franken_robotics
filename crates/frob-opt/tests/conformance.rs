//! Conformance & counterexample verification suite for `frob-opt` (`N28b-02`, `N23b-35`, `N24c-31`, `N28c-35`).

use frob_opt::curve_fit::{CurveFitOutcome, fit_controller_budget_curve};
use frob_opt::item_bank::{ItemBankError, estimate_defensive_mixture, refuse_with_tier_correction};
use frob_opt::lineage::bisect;
use frob_opt::selecting_rung::{finalist_check, winner_check};

#[test]
fn n28b_02_non_monotone_history_reports_true_first_failure() {
    let history = [true, false, true, true, true, false];
    let res = bisect(&history);
    assert_eq!(res.first_failure_index, Some(1));
    assert!(res.non_monotone_detected);
    assert!(!res.no_auth.execution_authorized.as_bool());
}

#[test]
fn n23b_35_cx511_forty_design_rung_rejects_k2_and_accepts_k3() {
    // True scores strictly descending 40..1; predicted ranks swap #1 down to #3 so tau remains > 0.99.
    let true_scores: Vec<f64> = (0..40).map(|i| 40.0 - i as f64).collect();
    let mut pred_scores = true_scores.clone();
    pred_scores[0] = 37.5; // true #1 placed 3rd behind indices 1 (39.0) and 2 (38.0)

    let k2 = winner_check(&true_scores, &pred_scores, 2, 0.70, 0.0).expect("k=2 check");
    assert!(k2.kendall_tau > 0.90);
    assert_eq!(k2.true_winner_predicted_rank, 3);
    assert!(!k2.winner_contained);
    assert!(!k2.accepted);
    assert_eq!(
        k2.refusal_reason,
        Some("winner-not-contained-in-retained-cut")
    );

    let k3 = winner_check(&true_scores, &pred_scores, 3, 0.70, 0.0).expect("k=3 check");
    assert!(k3.winner_contained);
    assert!(k3.accepted);
    assert!(k3.retained_regret.abs() < 1.0e-12);
}

#[test]
fn selecting_rung_requires_finite_regret_only_at_the_requested_cut() {
    let predicted = [7., 9., 8., 6., 5., 4.];
    for loss in [f64::from_bits(1), 1e-9, 1e308, f64::MAX] {
        let truth = [loss, 0., -1., -2., -3., -4.];
        let cut = finalist_check(&truth, &predicted, 2, 1, 0.7, 0.0).unwrap();
        assert!(!cut.winner.winner_contained);
        assert_eq!(cut.winner.retained_regret, loss);
    }

    let truth = [1e308, -9.9e307, -1e308, -1.01e308, -1.1e308, -1.2e308];
    assert!(finalist_check(&truth, &predicted, 2, 1, 0.7, 0.0).is_none());
    assert!(winner_check(&truth, &predicted, 2, 0.7, 0.0).is_none());
    let kept = finalist_check(&truth, &predicted, 3, 1, 0.7, 0.0).unwrap();
    assert!(kept.admissible);
    assert_eq!(kept.winner.retained_regret, 0.0);
}

#[test]
fn finalist_check_counts_the_whole_true_tie_in_any_input_order() {
    let truth = [9.0, 8.0, 8.0, 7.0, 6.0, 5.0];
    let predicted = [9.0, 8.0, 6.0, 7.0, 5.0, 4.0];
    let cut = finalist_check(&truth, &predicted, 2, 2, 0.7, 0.0).unwrap();
    assert!(cut.winner.accepted);
    assert_eq!(cut.containment_rank, 4);
    assert_eq!(cut.top_k_recall, 2.0 / 3.0);
    assert!(!cut.admissible);
    let mut reordered = predicted;
    reordered.swap(1, 2);
    assert_eq!(
        finalist_check(&truth, &reordered, 2, 2, 0.7, 0.0),
        Some(cut)
    );

    let kept = finalist_check(&truth, &predicted, 4, 2, 0.7, 0.0).unwrap();
    assert_eq!(kept.containment_rank, 4);
    assert_eq!(kept.top_k_recall, 1.0);
    assert!(kept.admissible);
}

#[test]
fn finalist_check_uses_the_worst_predicted_rank_including_signed_zero() {
    let truth = [9.0, 8.0, 7.0, 6.0];
    for predicted in [[9.0, 0.0, -0.0, -1.0], [9.0, 7.0, 7.0, 6.0]] {
        let cut = finalist_check(&truth, &predicted, 2, 2, 0.7, 0.0).unwrap();
        assert_eq!(cut.containment_rank, 3);
        assert_eq!(cut.top_k_recall, 0.5);
        assert!(!cut.admissible);
        let kept = finalist_check(&truth, &predicted, 3, 2, 0.7, 0.0).unwrap();
        assert_eq!(kept.top_k_recall, 1.0);
        assert!(kept.admissible);
    }
}

#[test]
fn finalist_check_distinguishes_all_tied_winners_from_any_winner() {
    let truth = [9.0, 9.0, 7.0, 6.0];
    let predicted = [9.0, 8.0, 7.0, 6.0];
    let cut = finalist_check(&truth, &predicted, 1, 1, 0.7, 0.0).unwrap();
    assert_eq!(
        cut.winner,
        winner_check(&truth, &predicted, 1, 0.7, 0.0).unwrap()
    );
    assert!(cut.winner.accepted);
    assert_eq!(cut.containment_rank, 2);
    assert_eq!(cut.top_k_recall, 0.5);
    assert!(!cut.admissible);
    for (k, m) in [(0, 1), (1, 0), (5, 1), (1, 5)] {
        assert!(finalist_check(&truth, &predicted, k, m, 0.7, 0.0).is_none());
    }
}

#[test]
fn n24c_31_item_bank_requires_defensive_mixture_and_refuses_tier_correction() {
    let values = [1.0, 0.0, 2.0, 0.5];
    let target = [0.25, 0.25, 0.25, 0.25];
    let proposal = [0.7, 0.1, 0.1, 0.1];

    assert_eq!(
        estimate_defensive_mixture(&values, &target, &proposal, 0.0),
        Err(ItemBankError::MissingDefensiveMixture)
    );

    let est = estimate_defensive_mixture(&values, &target, &proposal, 0.2)
        .expect("defensive mixture must succeed");
    assert!(est.realized_variance > 0.0);
    assert!(est.realized_half_width_95 > 0.0);

    let err = refuse_with_tier_correction(10.0, 20.0, true)
        .expect_err("composed 10 * 20 = 200 weight product must be refused");
    assert_eq!(
        err,
        ItemBankError::TierCorrectionCompositionRefused {
            item_bank_max_weight_milli: 10_000,
            tier_correction_max_weight_milli: 20_000,
            composed_max_weight_milli: 200_000,
        }
    );
    assert!(refuse_with_tier_correction(10.0, 20.0, false).is_ok());
}

#[test]
fn n28c_35_curve_fit_accepts_clean_asymptote_and_refuses_unfit_threshold() {
    let clean = [(1.0, 1.20), (2.0, 0.70), (4.0, 0.45), (10.0, 0.30)];
    match fit_controller_budget_curve(&clean, 0.99, 1.0e-6) {
        CurveFitOutcome::Fitted { j_inf, slope, .. } => {
            assert!((j_inf - 0.20).abs() < 1.0e-9);
            assert!((slope - 1.00).abs() < 1.0e-9);
        }
        other => panic!("expected clean fit, got {other:?}"),
    }

    // Step/threshold cliff that cannot be fit by smooth inverse budget curve.
    let threshold = [
        (1.0, 1.00),
        (2.0, 1.00),
        (4.0, 0.98),
        (8.0, 0.20),
        (16.0, 0.20),
    ];
    match fit_controller_budget_curve(&threshold, 0.95, 0.05) {
        CurveFitOutcome::CurveUnfit { reason, .. } => {
            assert_eq!(reason, "fit-below-threshold");
        }
        other => panic!("expected CurveUnfit refusal, got {other:?}"),
    }
}

#[test]
fn item_bank_rejects_overflowing_weighted_samples() {
    let values = [1.0e308, -1.0e308];
    let target = [1.0, 1.0];
    let proposal = [0.5, 0.5];
    assert_eq!(
        estimate_defensive_mixture(&values, &target, &proposal, 0.5),
        Err(ItemBankError::InvalidSamples)
    );
}

#[test]
fn curve_fit_rejects_overflowing_inputs_instead_of_fitting_nan() {
    let huge_y = [(1.0, 1.0e200), (2.0, -1.0e200), (4.0, 1.0e200)];
    assert!(matches!(
        fit_controller_budget_curve(&huge_y, 0.95, 0.05),
        CurveFitOutcome::CurveUnfit { .. }
    ));

    let tiny_b = [(1.0e-309, 1.0), (2.0, 0.7), (4.0, 0.45)];
    assert!(matches!(
        fit_controller_budget_curve(&tiny_b, 0.95, 0.05),
        CurveFitOutcome::CurveUnfit { .. }
    ));
}

#[test]
fn kendall_tau_preserves_order_across_extreme_finite_scales_and_signed_zero() {
    use frob_opt::selecting_rung::kendall_tau;

    // Tiny finite differences previously underflowed dt * dp == 0.0 (falsely counted as ties).
    let tiny = [1.0e-200, 2.0e-200, 3.0e-200];
    assert_eq!(kendall_tau(&tiny, &tiny), Some(1.0));

    // Huge opposing values previously overflowed (a - b) -> +-inf; ordering remains exact.
    let huge = [-1.0e308, 0.0, 1.0e308];
    let huge_rev = [1.0e308, 0.0, -1.0e308];
    assert_eq!(kendall_tau(&huge, &huge_rev), Some(-1.0));

    // -0.0 and +0.0 remain an exact tie.
    assert_eq!(kendall_tau(&[-0.0, 0.0], &[1.0, 2.0]), Some(0.0));
}

#[test]
fn winner_check_accepts_tied_true_winner_and_refuses_flat_predictor_ties() {
    // Tied true #1 winners: retaining design 1 (true_score == 10.0) must be accepted.
    let tied_true = [10.0, 10.0, 1.0];
    let pred_pick_second = [9.0, 10.0, 1.0];
    let v_tied = winner_check(&tied_true, &pred_pick_second, 1, 0.0, 0.0).expect("tied true");
    assert!(v_tied.winner_contained);
    assert_eq!(v_tied.true_winner_predicted_rank, 1);
    assert!(v_tied.accepted);
    assert!(v_tied.retained_regret.abs() < 1e-12);

    // Uninformative flat predictor: true winner at index 0 must NOT pass by index-order luck.
    let unique_true = [10.0, 1.0, 1.0];
    let flat_pred = [5.0, 5.0, 5.0];
    let v_flat = winner_check(&unique_true, &flat_pred, 1, 0.0, 0.0).expect("flat predictor");
    assert!(!v_flat.winner_contained);
    assert!(!v_flat.accepted);
    assert_eq!(
        v_flat.refusal_reason,
        Some("winner-not-contained-in-retained-cut")
    );
}
