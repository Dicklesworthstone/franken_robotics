#![forbid(unsafe_code)]

//! Owned integration & negative-control test suite for `RCB-19` AC1/AC3 (`frob-arena`):
//! Burnside / Orbit-Stabilizer exact `< 1e-12` weighted equivalence (`2x`–`4x` rollout
//! compression on `C_2`/`D_2` symmetric worlds) and automatic `OrbitCompressionBypass`
//! on planted `0.5 deg` asymmetric terrain slope (`delta_sym > 1e-11`).

use frob_arena::study::orbit_compress::{
    MAX_EQUIVARIANCE_DEFECT, OrbitCompressionMode, evaluate_with_orbit_compression,
};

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

#[test]
fn orbit_compression_avoids_overflow_on_large_finite_scores_and_preserves_subnormals() {
    let keys = vec![
        "orbit-a".to_owned(),
        "orbit-a".to_owned(),
        "orbit-a".to_owned(),
        "orbit-a".to_owned(),
        "orbit-b".to_owned(),
        "orbit-b".to_owned(),
        "orbit-b".to_owned(),
        "orbit-b".to_owned(),
    ];

    // Large finite values near f64::MAX previously overflowed raw sum / v * orbit_weight to +inf.
    let huge = 1.0e308_f64;
    let compressed =
        evaluate_with_orbit_compression(&keys, 0.0, |_| huge).expect("compressed huge");
    assert_eq!(compressed.mode, OrbitCompressionMode::OrbitCompressed);
    assert!(compressed.weighted_mean.is_finite());
    assert!(((compressed.weighted_mean - huge) / huge).abs() <= 1e-12);

    let bypassed = evaluate_with_orbit_compression(&keys, 1.0, |_| huge).expect("bypassed huge");
    assert_eq!(bypassed.mode, OrbitCompressionMode::OrbitCompressionBypass);
    assert!(bypassed.weighted_mean.is_finite());
    assert!(((bypassed.weighted_mean - huge) / huge).abs() <= 1e-12);

    // Opposite-sign f64::MAX values cancel cleanly without losing ordinary terms.
    let mixed_keys: Vec<String> = (0..4).map(|i| format!("k-{i}")).collect();
    let mixed = [f64::MAX, -f64::MAX, 1.0, 3.0];
    let mixed_eval =
        evaluate_with_orbit_compression(&mixed_keys, 0.0, |i| mixed[i]).expect("mixed huge");
    assert!((mixed_eval.weighted_mean - 1.0).abs() <= 1e-12);

    // Subnormal values are not shifted downward into zero.
    let tiny = 1.0e-315_f64;
    let subnormal = evaluate_with_orbit_compression(&keys, 0.0, |_| tiny).expect("subnormal");
    assert!((subnormal.weighted_mean - tiny).abs() <= 1e-320);
}

fn check_both_modes(keys: &[&str], scores: &[f64], representatives: &[usize], expected: f64) {
    use OrbitCompressionMode::{OrbitCompressed, OrbitCompressionBypass};

    let keys: Vec<_> = keys.iter().map(|key| (*key).to_owned()).collect();
    let dense: Vec<_> = (0..keys.len()).collect();
    let limit = 1e-11_f64;
    for (defect, mode, indices) in [
        (limit, OrbitCompressed, representatives),
        (limit.next_up(), OrbitCompressionBypass, dense.as_slice()),
    ] {
        let mut calls = Vec::new();
        let summary = evaluate_with_orbit_compression(&keys, defect, |i| {
            calls.push(i);
            scores[i]
        })
        .expect("finite scores");
        assert_eq!(summary.mode, mode);
        assert_eq!(calls, indices);
        assert_eq!(summary.full_rollouts, keys.len());
        assert_eq!(summary.executed_rollouts, indices.len());
        let ratio = keys.len() as f64 / indices.len() as f64;
        assert_eq!(summary.compression_ratio, ratio);
        assert_eq!(summary.max_equivariance_defect, defect);
        let actual = summary.weighted_mean.to_bits();
        assert_eq!(actual, expected.to_bits(), "{mode:?} {scores:?}");
    }
}

#[test]
fn symmetric_orbit_mean_survives_input_and_key_permutations() {
    let large = 18_014_398_509_481_984.0; // 2^54
    let scores = [large, 1.0, -large, large, 1.0, -large];
    let mean = 1.0 / 3.0;
    check_both_modes(&["a", "c", "b", "a", "c", "b"], &scores, &[0, 2, 1], mean);
    check_both_modes(&["a", "b", "c", "a", "b", "c"], &scores, &[0, 1, 2], mean);
    check_both_modes(
        &["c", "b", "b", "a", "a", "c"],
        &[1.0, -large, -large, large, large, 1.0],
        &[3, 1, 0],
        mean,
    );
}

#[test]
fn orbit_multiplicity_is_exact_before_cancellation() {
    // Rounding each product before summation changes the exact sum from 0 to 2.
    let x = 9_007_199_254_740_992.0; // 2^53
    check_both_modes(
        &["a", "a", "a", "b", "b", "b", "c"],
        &[x + 2.0, x + 2.0, x + 2.0, -x, -x, -x, -6.0],
        &[0, 3, 6],
        0.0,
    );
    check_both_modes(
        &["a", "b", "a", "c", "c"],
        &[f64::MAX, 5.0, f64::MAX, -f64::MAX, -f64::MAX],
        &[0, 1, 3],
        1.0,
    );
    check_both_modes(&["a", "a", "a"], &[f64::MAX; 3], &[0], f64::MAX);
}

#[test]
fn orbit_mean_rounds_once_even_at_binary64_boundaries() {
    let tiny = f64::from_bits(1);
    let odd = 1.0_f64.next_up();
    let normal = f64::MIN_POSITIVE;
    for (left, right, expected) in [
        (0.0, tiny, 0.0),
        (0.0, -tiny, -0.0),
        (tiny, 2.0 * tiny, 2.0 * tiny),
        (-tiny, -2.0 * tiny, -2.0 * tiny),
        (normal.next_down(), normal, normal),
        (1.0, odd, 1.0),
        (odd, odd.next_up(), odd.next_up()),
        (2.0_f64.next_down(), 2.0, 2.0),
    ] {
        check_both_modes(&["a", "b"], &[left, right], &[0, 1], expected);
    }
    check_both_modes(
        &["a", "b", "c"],
        &[f64::MAX, 3.0 * tiny, -f64::MAX],
        &[0, 1, 2],
        tiny,
    );
}

#[test]
fn invalid_inputs_stop_orbit_evaluation_immediately() {
    let keys = ["b", "b", "a", "c"].map(String::from);
    assert!(evaluate_with_orbit_compression(&[], 0.0, |_| unreachable!()).is_none());
    for defect in [-1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(evaluate_with_orbit_compression(&keys, defect, |_| unreachable!()).is_none());
    }
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for (defect, expected) in [(MAX_EQUIVARIANCE_DEFECT, [2, 0]), (1.0, [0, 1])] {
            let mut calls = Vec::new();
            let summary = evaluate_with_orbit_compression(&keys, defect, |i| {
                calls.push(i);
                if i == expected[1] { bad } else { 1.0 }
            });
            assert!(summary.is_none());
            assert_eq!(calls, expected);
        }
    }
}
