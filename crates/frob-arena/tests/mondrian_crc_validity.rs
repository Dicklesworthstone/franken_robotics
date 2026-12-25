#![forbid(unsafe_code)]

//! Owned integration & negative-control test suite for `RCB-17` (`frob-arena`):
//! Stratum-conditioned Mondrian Conformal Risk Control, `<30` bucket starvation
//! parent-phylum merge, and fail-closed split-boundary leakage guard.

use frob_arena::study::mondrian_crc::{
    CalibrationPoint, MIN_STRATUM_CALIBRATION_SIZE, MondrianCrcCalibrator, MondrianCrcError,
};

#[test]
fn mondrian_crc_controls_coverage_merges_starved_buckets_and_refuses_split_leakage() {
    let mut cal = Vec::new();
    // Stratum "tile-flat" has 50 points (>= 30 -> own calibrated pool)
    for i in 0..50usize {
        cal.push(CalibrationPoint {
            episode_id: format!("cal-tile-{i:03}"),
            stratum: "tile-flat".to_owned(),
            parent_phylum: "indoor-rigid".to_owned(),
            nonconformity: 0.01 * ((i + 1) as f64),
            loss: if i >= 45 { 0.8 } else { 0.05 },
        });
    }
    // Stratum "wet-marble" has only 12 points (< 30 -> MUST merge to parent_phylum "indoor-rigid")
    for i in 0..12usize {
        cal.push(CalibrationPoint {
            episode_id: format!("cal-marble-{i:03}"),
            stratum: "wet-marble".to_owned(),
            parent_phylum: "indoor-rigid".to_owned(),
            nonconformity: 0.02 * ((i + 1) as f64),
            loss: 0.1,
        });
    }

    let fitted = MondrianCrcCalibrator::fit(&cal, 0.10, 0.15).expect("fit Mondrian CRC");
    let tile = fitted
        .threshold_for("tile-flat", Some("indoor-rigid"))
        .expect("tile-flat threshold");
    assert!(!tile.merged_to_parent);
    assert_eq!(tile.sample_size, 50);
    assert!(tile.quantile_threshold >= 0.45 && tile.quantile_threshold <= 0.50);
    assert!(tile.risk_upper_bound <= 0.15);

    let marble = fitted
        .threshold_for("wet-marble", Some("indoor-rigid"))
        .expect("wet-marble threshold");
    assert!(
        marble.merged_to_parent,
        "bucket < {MIN_STRATUM_CALIBRATION_SIZE} MUST merge to parent phylum"
    );
    assert_eq!(marble.effective_pool, "indoor-rigid");
    assert_eq!(marble.sample_size, 62);

    // Disjoint test IDs pass cleanly
    assert!(
        fitted
            .verify_disjoint_test_ids(&["test-001", "test-002", "test-003"])
            .is_ok()
    );

    // Negative control (RCB-17 AC3): overlapping calibration/test ID MUST fail closed
    let leak = fitted.verify_disjoint_test_ids(&["test-001", "cal-tile-007", "test-009"]);
    assert_eq!(
        leak,
        Err(MondrianCrcError::SplitBoundaryLeakage {
            overlapping_ids: vec!["cal-tile-007".to_owned()]
        })
    );

    // Strict risk_tau tightening: when alpha=0.10 quantile leaves risk_upper_bound > risk_tau,
    // compute_pool_calibration must raise quantile_threshold until risk_upper_bound <= risk_tau.
    let tight = MondrianCrcCalibrator::fit(&cal, 0.10, 0.05).expect("fit tight CRC");
    let tight_tile = tight
        .threshold_for("tile-flat", Some("indoor-rigid"))
        .expect("tight tile-flat");
    assert!(
        tight_tile.quantile_threshold > tile.quantile_threshold,
        "strict risk_tau=0.05 must tighten quantile above alpha=0.10 threshold"
    );
    assert!(
        tight_tile.risk_upper_bound <= 0.05,
        "tightened risk bound {} exceeded risk_tau=0.05",
        tight_tile.risk_upper_bound
    );

    // Finite-sample conformal validity: when ceil((n+1)*(1-alpha)) > n, threshold MUST be +inf
    let tiny: Vec<CalibrationPoint> = (0..5)
        .map(|i| CalibrationPoint {
            episode_id: format!("tiny-{i}"),
            stratum: "tiny-stratum".to_owned(),
            parent_phylum: "tiny-phylum".to_owned(),
            nonconformity: 0.1 * ((i + 1) as f64),
            loss: 0.2,
        })
        .collect();
    let tiny_fit = MondrianCrcCalibrator::fit(&tiny, 0.10, 0.50).expect("fit tiny");
    let tiny_cal = tiny_fit
        .threshold_for("tiny-stratum", Some("tiny-phylum"))
        .expect("tiny threshold");
    assert!(
        tiny_cal.quantile_threshold.is_infinite() && tiny_cal.quantile_threshold.is_sign_positive(),
        "ceil((5+1)*0.9)=6 > 5 must yield +inf finite-sample conformal threshold, got {}",
        tiny_cal.quantile_threshold
    );
}

#[test]
fn mondrian_crc_tightens_threshold_for_risk_tau_and_returns_inf_on_small_sample_quantile() {
    // 1. Small calibration pool (n = 10) at alpha = 0.05 has ceil((10+1)*0.95) = 11 > 10:
    //    finite-sample split-conformal coverage requires threshold = +infinity (never clamp to max).
    let small: Vec<CalibrationPoint> = (0..10usize)
        .map(|i| CalibrationPoint {
            episode_id: format!("small-{i:02}"),
            stratum: "tiny".to_owned(),
            parent_phylum: "tiny-phylum".to_owned(),
            nonconformity: 0.1 * ((i + 1) as f64),
            loss: 1.0,
        })
        .collect();
    let small_fit = MondrianCrcCalibrator::fit(&small, 0.05, 0.25).expect("fit tiny pool");
    let tiny = small_fit
        .threshold_for("tiny", Some("tiny-phylum"))
        .expect("tiny threshold");
    assert!(
        tiny.quantile_threshold.is_infinite() && tiny.quantile_threshold.is_sign_positive(),
        "n=10 at alpha=0.05 must return +inf conformal quantile, got {}",
        tiny.quantile_threshold
    );

    // 2. Angelopoulos CRC tightening: with alpha = 0.20 (loose coverage) and risk_tau = 0.05
    //    (strict expected loss bound) on n = 50 unit-loss points, q_alpha leaves 10/51 = 0.196 > 0.05,
    //    so CRC must tighten q_hat upward until risk_upper_bound <= 0.05.
    let strict_risk: Vec<CalibrationPoint> = (0..50usize)
        .map(|i| CalibrationPoint {
            episode_id: format!("crc-{i:03}"),
            stratum: "strict-loss".to_owned(),
            parent_phylum: "strict-phylum".to_owned(),
            nonconformity: 0.02 * ((i + 1) as f64),
            loss: 1.0,
        })
        .collect();
    let crc_fit = MondrianCrcCalibrator::fit(&strict_risk, 0.20, 0.05).expect("fit strict CRC");
    let strict = crc_fit
        .threshold_for("strict-loss", Some("strict-phylum"))
        .expect("strict-loss threshold");
    assert!(
        strict.risk_upper_bound <= 0.05 + 1e-12,
        "CRC must tighten threshold so risk_upper_bound <= risk_tau=0.05, got {}",
        strict.risk_upper_bound
    );
    assert!(
        strict.quantile_threshold >= 0.98 - 1e-12,
        "expected tightened threshold >= 0.98 for risk_tau=0.05 on n=50 unit-loss points, got {}",
        strict.quantile_threshold
    );
}

#[test]
fn mondrian_crc_refuses_conflicting_parent_phylum_within_a_stratum() {
    let points = vec![
        CalibrationPoint {
            episode_id: "ep-01".to_owned(),
            stratum: "wet-marble".to_owned(),
            parent_phylum: "indoor-rigid".to_owned(),
            nonconformity: 0.1,
            loss: 0.1,
        },
        CalibrationPoint {
            episode_id: "ep-02".to_owned(),
            stratum: "wet-marble".to_owned(),
            parent_phylum: "outdoor-wet".to_owned(),
            nonconformity: 0.2,
            loss: 0.1,
        },
    ];
    let err = MondrianCrcCalibrator::fit(&points, 0.10, 0.20)
        .expect_err("conflicting parent_phylum for one stratum must fail closed");
    assert_eq!(
        err,
        MondrianCrcError::ConflictingParentPhylum {
            stratum: "wet-marble".to_owned(),
            first_parent: "indoor-rigid".to_owned(),
            conflicting_parent: "outdoor-wet".to_owned(),
        }
    );
}
