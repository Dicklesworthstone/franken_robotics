#![forbid(unsafe_code)]

//! Owned integration & negative-control test suite for `RCB-19` AC1/AC3 (`frob-arena`):
//! Burnside / Orbit-Stabilizer exact `< 1e-12` weighted equivalence (`2x`–`4x` rollout
//! compression on `C_2`/`D_2` symmetric worlds) and automatic `OrbitCompressionBypass`
//! on planted `0.5 deg` asymmetric terrain slope (`delta_sym > 1e-11`).

use frob_arena::study::orbit_compress::{OrbitCompressionMode, evaluate_with_orbit_compression};

#[test]
fn orbit_compression_achieves_exact_4x_d2_equivalence_and_bypasses_on_asymmetry() {
    // 16 symmetric D_2 world perturbations grouped into 4 canonical orbits of size 4 each (4x speedup)
    let mut keys = Vec::new();
    let mut symmetric_scores = Vec::new();
    for orbit_id in 0..4usize {
        let base_score = 0.25 * ((orbit_id + 1) as f64);
        for _g in 0..4usize {
            keys.push(format!("d2-orbit-{orbit_id}"));
            symmetric_scores.push(base_score);
        }
    }

    let exact_dense_mean = symmetric_scores.iter().sum::<f64>() / (symmetric_scores.len() as f64);
    let summary = evaluate_with_orbit_compression(&keys, 1e-14, |idx| symmetric_scores[idx])
        .expect("compressed eval");
    assert_eq!(summary.mode, OrbitCompressionMode::OrbitCompressed);
    assert_eq!(summary.full_rollouts, 16);
    assert_eq!(summary.executed_rollouts, 4);
    assert!((summary.compression_ratio - 4.0).abs() <= 1e-12);
    assert!(
        (summary.weighted_mean - exact_dense_mean).abs() < 1e-12,
        "orbit-weighted mean drifted beyond 1e-12"
    );

    // Negative control (RCB-19 AC3): 0.5 deg asymmetric terrain slope induces delta_sym = 8.7e-3 > 1e-11
    let mut asymmetric_scores = symmetric_scores.clone();
    asymmetric_scores[1] += 0.087; // Breaks symmetry inside orbit 0!
    let asym_dense_mean = asymmetric_scores.iter().sum::<f64>() / (asymmetric_scores.len() as f64);
    let bypassed = evaluate_with_orbit_compression(&keys, 8.7e-3, |idx| asymmetric_scores[idx])
        .expect("bypassed eval");
    assert_eq!(bypassed.mode, OrbitCompressionMode::OrbitCompressionBypass);
    assert_eq!(bypassed.executed_rollouts, 16);
    assert!((bypassed.compression_ratio - 1.0).abs() <= 1e-12);
    assert!((bypassed.weighted_mean - asym_dense_mean).abs() <= 1e-12);
}
