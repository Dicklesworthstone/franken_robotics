#![deny(unsafe_code)]

//! Owned integration & negative-control test suite for `RCB-05B` (`BD-020`, Lever M9):
//! - 64-byte aligned Structure-of-Arrays (`AlignedBlock16`) layout proof,
//! - Bit-exact `K-cay-step` parity between `frob-kir` SoA `batch-cpu` kernel and scalar reference,
//! - Fixed-shape binary pairwise reduction tree bit-identity across tile widths (1, 2, 4, 8, 16, 32, 64),
//! - Negative control (`NC-0414` style): naive reordered reduction diverges on cancellation inputs.

use core::mem::align_of;

use frob_kir::cay_step::k_cay_step_program;
use frob_kir::pairwise_reduce::{
    pairwise_sum_f32, pairwise_sum_f64, reversed_linear_sum_f32, tiled_pairwise_sum_f32,
};
use frob_kir::soa_layout::{
    AlignedBlock16, KCayLaneInput, KCayStepSoaBatch, eval_k_cay_lane_strict,
};

#[test]
fn soa_blocks_are_64_byte_aligned_and_match_scalar_k_cay_step_bit_for_bit() {
    assert_eq!(align_of::<AlignedBlock16>(), 64);

    // Confirm canonical frob.kir/1 program builds cleanly alongside the SoA batch kernel
    let prog = k_cay_step_program().expect("K-cay-step IR program");
    assert_eq!(prog.name, "K-cay-step");

    // 37 lanes (non-multiple of 16 to exercise partial tail block cleanly)
    let mut lanes = Vec::with_capacity(37);
    for i in 0..37usize {
        let t = (i as f32) * 0.03;
        let qw = (1.0 - 0.1 * t * t).max(0.5);
        let qx = 0.05 * t;
        let qy = -0.03 * t;
        let qz = 0.02 * t;
        let inv_n = 1.0 / (qw * qw + qx * qx + qy * qy + qz * qz).sqrt();
        lanes.push(KCayLaneInput {
            q: [qw * inv_n, qx * inv_n, qy * inv_n, qz * inv_n],
            p: [0.1 * (i as f32), -0.2 * (i as f32), 0.5],
            w: [0.25, -0.4, 0.15 + 0.01 * (i as f32)],
            v: [0.5, 0.1, -0.2],
            h: 1.0 / 480.0,
        });
    }

    let batch = KCayStepSoaBatch::from_lanes(&lanes);
    assert_eq!(batch.count, 37);
    assert_eq!(batch.qw.len(), 3); // ceil(37/16) = 3 cache-line blocks

    let out = batch.eval_batch_cpu();
    for (i, &lane) in lanes.iter().enumerate() {
        let got = out.lane(i).expect("lane output");
        let expected = eval_k_cay_lane_strict(lane);
        for c in 0..4 {
            assert_eq!(got.q_out[c].to_bits(), expected.q_out[c].to_bits());
        }
        assert_eq!(got.d.to_bits(), expected.d.to_bits());
        for c in 0..3 {
            assert_eq!(got.p_out[c].to_bits(), expected.p_out[c].to_bits());
        }
        // Unit-norm preservation: |q_out|^2 == d (within f32 precision of unit input q)
        let q_norm_sq = got.q_out[0] * got.q_out[0]
            + got.q_out[1] * got.q_out[1]
            + got.q_out[2] * got.q_out[2]
            + got.q_out[3] * got.q_out[3];
        assert!(
            (q_norm_sq - got.d).abs() < 1e-5,
            "lane {i}: |q'|^2={q_norm_sq} vs d={}",
            got.d
        );
    }
    assert!(out.lane(37).is_none());
}

#[test]
fn fixed_shape_pairwise_reduction_is_bit_identical_across_worker_tile_sizes() {
    // Power-of-two length (128) with cancellation terms sensitive to reassociation
    let mut vals = Vec::with_capacity(128);
    for i in 0..128usize {
        let v = match i % 4 {
            0 => 1.0e7f32,
            1 => 1.0f32 / ((i + 3) as f32),
            2 => -1.0e7f32,
            _ => 0.333_333_34f32,
        };
        vals.push(v);
    }

    let ref_sum = pairwise_sum_f32(&vals);
    for tile in [1usize, 2, 4, 8, 16, 32, 64, 128] {
        let tiled = tiled_pairwise_sum_f32(&vals, tile);
        assert_eq!(
            tiled.to_bits(),
            ref_sum.to_bits(),
            "tile={tile} drifted from canonical binary tree reduction"
        );
    }

    // f64 pairwise sum matches exact expected sum on clean dyadic values
    let dyadic = [0.5f64, 0.25, 0.125, 0.125, 1.0, 2.0, 4.0];
    assert_eq!(pairwise_sum_f64(&dyadic), 8.0);

    // Negative control: naive reversed linear accumulation breaks bit-identity on cancellation inputs
    // (1e8, not 1e7: below 2^24 every partial sum here is exact and no order can differ).
    let mut bad_vec = vec![1.0e8f32, 1.0f32, 1.0f32, -1.0e8f32];
    bad_vec.extend_from_slice(&[1.0f32, 1.0f32, 1.0f32, 1.0f32]);
    let tree_sum = pairwise_sum_f32(&bad_vec);
    let rev_sum = reversed_linear_sum_f32(&bad_vec);
    assert_ne!(
        tree_sum.to_bits(),
        rev_sum.to_bits(),
        "negative control must distinguish fixed-tree reduction from reordered linear accumulation"
    );
}

#[test]
fn fixed_shape_pairwise_reduction_holds_for_non_power_of_two_and_pow2_plus_one_lengths() {
    // Regression: `(n - 1).next_power_of_two() >> 1` gave `2^(k-1)` instead of `2^k` for
    // every `n = 2^k + 1` (3, 5, 9, 17, 33, 65, 129), breaking tree isomorphism across tiles.
    let exact_5 = [1.0f32, 1.0f32, 1.0e7f32, -1.0e7f32, 0.25f32];
    let ref_5 = pairwise_sum_f32(&exact_5);
    assert_eq!(
        tiled_pairwise_sum_f32(&exact_5, 2).to_bits(),
        ref_5.to_bits(),
        "n=5 tile=2 must be bit-identical to canonical tree"
    );
    assert_eq!(
        tiled_pairwise_sum_f32(&exact_5, 4).to_bits(),
        ref_5.to_bits(),
        "n=5 tile=4 must be bit-identical to canonical tree"
    );

    for len in [0usize, 1, 2, 3, 4, 5, 6, 7, 9, 13, 17, 33, 37, 65, 129] {
        let vals: Vec<f32> = (0..len)
            .map(|i| match i % 5 {
                0 => 1.0e7f32,
                1 => 1.0f32 / ((i + 3) as f32),
                2 => -1.0e7f32,
                3 => 0.125f32 * ((i % 7) as f32 + 1.0),
                _ => -0.333_333_34f32,
            })
            .collect();
        let ref_sum = pairwise_sum_f32(&vals);
        for tile in [0usize, 1, 2, 4, 8, 16, 32, 64, 128, 256, usize::MAX] {
            let tiled = tiled_pairwise_sum_f32(&vals, tile);
            assert_eq!(
                tiled.to_bits(),
                ref_sum.to_bits(),
                "len={len} tile={tile} drifted from canonical binary tree"
            );
        }
    }
}
