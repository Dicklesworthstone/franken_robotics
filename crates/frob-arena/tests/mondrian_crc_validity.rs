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
}
