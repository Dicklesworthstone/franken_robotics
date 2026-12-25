#![forbid(unsafe_code)]

//! Owned integration tests for `frob-autopsy` Level-3 Rough-Path Signatures (`RCB-18`).

use std::f64::consts::TAU;

use frob_autopsy::{
    RoughSigError, RoughSignature, chen_multiply, compute_level3_signature, signature_distance,
};

#[test]
fn rough_signature_detects_mean_variance_matched_phase_chatter_and_obeys_chen_reparam_invariance() {
    let n = 128;
    // Path A: in-phase oscillation (sin(t), sin(t)) -> zero phase-coupled chatter (zero Levy area)
    let mut in_phase = Vec::with_capacity(n + 1);
    // Path B: quadrature phase-coupled chatter (sin(t), cos(t)) -> IDENTICAL per-axis mean & variance!
    let mut chatter = Vec::with_capacity(n + 1);
    for k in 0..=n {
        let th = TAU * (k as f64) / (n as f64);
        in_phase.push(vec![th.sin(), th.sin()]);
        chatter.push(vec![th.sin(), th.cos()]);
    }

    let sig_in = compute_level3_signature(&in_phase).expect("sig in-phase");
    let sig_ch = compute_level3_signature(&chatter).expect("sig chatter");

    // In-phase oscillation has zero signed Levy area; quadrature chatter has area ~ -pi!
    assert!(sig_in.max_abs_levy_area() < 1e-12);
    assert!(sig_ch.max_abs_levy_area() > 3.0);
    let dist = signature_distance(&sig_in, &sig_ch).expect("distance");
    assert!(dist > 4.0);

    // Exact Chen identity on split path
    let left = compute_level3_signature(&chatter[..=64]).expect("left");
    let right = compute_level3_signature(&chatter[64..]).expect("right");
    let glued = chen_multiply(&left, &right).expect("chen");
    assert!(signature_distance(&glued, &sig_ch).expect("chen err") < 1e-11);

    // Exact reparameterization invariance: inserting intermediate collinear points along segments
    let mut warped = Vec::new();
    for w in chatter.windows(2) {
        warped.push(w[0].clone());
        warped.push(vec![
            0.3 * w[0][0] + 0.7 * w[1][0],
            0.3 * w[0][1] + 0.7 * w[1][1],
        ]);
    }
    warped.push(chatter.last().expect("last").clone());
    let sig_warped = compute_level3_signature(&warped).expect("warped");
    assert!(signature_distance(&sig_warped, &sig_ch).expect("reparam err") < 1e-11);

    // Negative control: d = 7 > 6 rejected cleanly
    let bad = vec![vec![0.0; 7], vec![1.0; 7]];
    assert_eq!(
        compute_level3_signature(&bad),
        Err(RoughSigError::DimensionOutOfBounds {
            observed: 7,
            max: 6
        })
    );

    // Overflowing segment/signature fails closed with NonFiniteSample instead of returning +inf
    let huge_path = vec![vec![-1e308], vec![1e308]];
    assert!(matches!(
        compute_level3_signature(&huge_path),
        Err(RoughSigError::NonFiniteSample { .. })
    ));

    // Malformed signature shape fails closed with DimensionMismatch instead of panicking
    let mut malformed = RoughSignature::identity(2);
    malformed.s2.pop();
    assert!(matches!(
        chen_multiply(&malformed, &RoughSignature::identity(2)),
        Err(RoughSigError::DimensionMismatch { .. })
    ));
    assert!(matches!(
        signature_distance(&malformed, &RoughSignature::identity(2)),
        Err(RoughSigError::DimensionMismatch { .. })
    ));
    // Truncated or NaN-poisoned s2 must propagate NaN from max_abs_levy_area instead of 0.0.
    assert!(malformed.max_abs_levy_area().is_nan());
    let mut nan_sig = RoughSignature::identity(2);
    nan_sig.s2[1] = f64::NAN;
    assert!(nan_sig.max_abs_levy_area().is_nan());
    // Diagonal NaN in s2 must also propagate NaN.
    let mut diag_nan = RoughSignature::identity(2);
    diag_nan.s2[0] = f64::NAN;
    assert!(diag_nan.max_abs_levy_area().is_nan());

    // Large opposite-sign off-diagonal s2 must not overflow levy_area(0, 1) to +inf.
    let huge_levy = RoughSignature {
        dim: 2,
        s1: vec![0.0; 2],
        s2: vec![0.0, 1.0e308, -1.0e308, 0.0],
        s3: vec![0.0; 8],
    };
    let area = huge_levy.levy_area(0, 1);
    assert!(area.is_finite() && ((area - 1.0e308) / 1.0e308).abs() < 1e-12);

    // signature_distance must not let an earlier Infinity mask a later NaN, and must not
    // underflow distinct subnormal signatures to 0.0.
    let inf_then_nan = RoughSignature {
        dim: 2,
        s1: vec![f64::INFINITY, f64::NAN],
        s2: vec![0.0; 4],
        s3: vec![0.0; 8],
    };
    assert!(
        signature_distance(&inf_then_nan, &RoughSignature::identity(2))
            .expect("distance")
            .is_nan()
    );
    let tiny = f64::from_bits(1);
    let sub_a = RoughSignature {
        dim: 1,
        s1: vec![tiny],
        s2: vec![0.0],
        s3: vec![0.0],
    };
    let sub_b = RoughSignature {
        dim: 1,
        s1: vec![-tiny],
        s2: vec![0.0],
        s3: vec![0.0],
    };
    let sub_d = signature_distance(&sub_a, &sub_b).expect("subnormal distance");
    assert!(sub_d > 0.0 && (sub_d - 2.0 * tiny).abs() <= tiny);
}
