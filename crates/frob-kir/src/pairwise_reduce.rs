#![deny(unsafe_code)]

//! Lever M9: Fixed-shape binary pairwise reduction trees for cross-backend floating-point
//! determinism (`BD-020`, `GATE-SPARK-00`, `RCB-05B`).
//!
//! Parallel GPU/CPU reductions produce bit-different sums whenever thread scheduling or
//! warp/tile size changes the parenthesization of floating-point additions. Fixing the
//! canonical binary tree topology (`split = floor(n/2)` or canonical power-of-two tree
//! padding with `+0.0`) guarantees bit-identical IEEE-754 sums across `batch-cpu`,
//! CUDA `trj`, and Metal M5 Ultra regardless of worker concurrency.

/// Largest power of two strictly less than `n` (for `n >= 2`), without overflow.
#[inline]
const fn largest_power_of_two_lt(n: usize) -> usize {
    1usize << (usize::BITS - 1 - (n - 1).leading_zeros())
}

/// Canonical fixed-shape binary pairwise reduction over `f32` slices.
///
/// The tree topology depends ONLY on `values.len()` — NEVER on thread/block/SIMD width.
/// Empty slices return `0.0`.
#[must_use]
pub fn pairwise_sum_f32(values: &[f32]) -> f32 {
    match values.len() {
        0 => 0.0,
        1 => values[0],
        2 => values[0] + values[1],
        n => {
            // Canonical power-of-two split: largest power of two strictly less than `n`.
            let split = largest_power_of_two_lt(n);
            let (left, right) = values.split_at(split);
            pairwise_sum_f32(left) + pairwise_sum_f32(right)
        }
    }
}

/// Canonical fixed-shape binary pairwise reduction over `f64` slices.
#[must_use]
pub fn pairwise_sum_f64(values: &[f64]) -> f64 {
    match values.len() {
        0 => 0.0,
        1 => values[0],
        2 => values[0] + values[1],
        n => {
            let split = largest_power_of_two_lt(n);
            let (left, right) = values.split_at(split);
            pairwise_sum_f64(left) + pairwise_sum_f64(right)
        }
    }
}

/// Emulate a multi-worker reduction that preserves the EXACT canonical binary tree shape
/// by reducing power-of-two tiles independently and merging in canonical tree order.
///
/// Proves bit-identity with [`pairwise_sum_f32`] for any power-of-two `tile_size`.
#[must_use]
pub fn tiled_pairwise_sum_f32(values: &[f32], tile_size: usize) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let tile = tile_size
        .max(1)
        .checked_next_power_of_two()
        .unwrap_or(1usize << (usize::BITS - 1));
    let partials: Vec<f32> = values.chunks(tile).map(pairwise_sum_f32).collect();
    pairwise_sum_f32(&partials)
}

/// Negative-control helper (`NC-0414` / contraction/reordering witness):
/// evaluates a naive reverse-order accumulation that intentionally breaks fixed-tree
/// associativity on ill-conditioned cancellation inputs.
#[must_use]
pub fn reversed_linear_sum_f32(values: &[f32]) -> f32 {
    let mut acc = 0.0f32;
    for &v in values.iter().rev() {
        acc += v;
    }
    acc
}
