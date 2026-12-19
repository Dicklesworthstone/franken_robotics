//! Independent exact rank of the Reynolds projection on Hom. Every matrix
//! unit belongs to a signed orbit. If its stabilizer changes sign, the
//! entire average vanishes. Otherwise the orbit contributes exactly one
//! nonzero basis vector with disjoint support. Never allocate (mn)^2.

use super::{AlgebraError, DenseMatrix, Result, SignedPermOp, invalid};
use crate::group::check_workspace;

pub(super) fn check_matrix(w: &DenseMatrix, rows: usize, cols: usize) -> Result<()> {
    for (expected, observed) in [(rows, w.rows()), (cols, w.cols())] {
        if expected != observed {
            return Err(AlgebraError::DimensionMismatch { expected, observed });
        }
    }
    if (0..rows).any(|i| (0..cols).any(|j| !w.get(i, j).is_finite())) {
        return Err(invalid("non-finite weight or gradient"));
    }
    Ok(())
}

pub(super) fn rank(input: &[SignedPermOp], output: &[SignedPermOp]) -> usize {
    let cols = input[0].perm.len();
    let rows = output[0].perm.len();
    let mut visited = vec![false; rows * cols];
    let mut rank = 0;
    for idx in 0..visited.len() {
        if visited[idx] {
            continue;
        }
        let (i, j) = (idx / cols, idx % cols);
        let mut vanishes = false;
        for (a, b) in input.iter().zip(output) {
            let to = b.perm[i] * cols + a.perm[j];
            visited[to] = true;
            vanishes |= to == idx && a.signs[j] != b.signs[i];
        }
        rank += usize::from(!vanishes);
    }
    rank
}

// Finite binary64 values are signed integers in units of 2^-1074. The
// largest term has 2098 bits. Up to 48 group elements need at most 2104
// bits plus a sign, with each uncarried bin below 2^(53+63+6).
const BINS: usize = 34;

fn carry(bins: &mut [i128; BINS]) {
    for i in 0..BINS - 1 {
        bins[i + 1] += bins[i] >> 64;
        bins[i] &= i128::from(u64::MAX);
    }
}

// Divide the exact sum once, rounding only the final mean to nearest
// with ties to even. Rescaling by the maximum loses small cancellation
// residuals and can even create a nonzero mean on an exact zero orbit.
fn mean(samples: &[(usize, usize, f64, f64)]) -> f64 {
    let (_, _, sign, first) = samples[0];
    let common = sign * first;
    if samples.iter().all(|&(_, _, s, x)| s * x == common) {
        return common;
    }
    let mut bins = [0_i128; BINS];
    for &(_, _, s, x) in samples {
        let bits = (s * x).to_bits();
        let exp = ((bits >> 52) & 0x7ff) as usize;
        let shift = exp.saturating_sub(1);
        let mantissa = (bits & ((1 << 52) - 1)) | (u64::from(exp != 0) << 52);
        let value = i128::from(mantissa) << (shift % 64);
        bins[shift / 64] += if bits >> 63 == 0 { value } else { -value };
    }
    carry(&mut bins);
    let negative = bins[BINS - 1] < 0;
    if negative {
        for bin in &mut bins {
            *bin = -*bin;
        }
        carry(&mut bins);
    }
    let divisor = samples.len() as u128;
    let mut rem = 0_u128;
    let mut q = [0_u64; BINS];
    for i in (0..BINS).rev() {
        let numerator = (rem << 64) | bins[i] as u128;
        q[i] = (numerator / divisor) as u64;
        rem = numerator % divisor;
    }
    let high = q.iter().rposition(|&word| word != 0).unwrap_or(0);
    let width = high * 64 + q[high].bit_width() as usize;
    let shift = width.saturating_sub(53);
    let (i, k) = (shift / 64, shift % 64);
    let mut mantissa = q[i] >> k;
    if k != 0 {
        mantissa |= q[i + 1] << (64 - k);
    }
    let odd = mantissa & 1 != 0;
    let round_up = if shift == 0 {
        2 * rem > divisor || (2 * rem == divisor && odd)
    } else {
        let j = (shift - 1) / 64;
        let half = 1_u64 << ((shift - 1) % 64);
        let tail = rem != 0 || q[j] & (half - 1) != 0 || q[..j].iter().any(|&v| v != 0);
        q[j] & half != 0 && (tail || odd)
    };
    // Including the hidden bit accounts for the normal exponent bias
    // and lets rounding carry through the subnormal and binade edges.
    let magnitude = ((shift as u64) << 52) + mantissa + u64::from(round_up);
    f64::from_bits((u64::from(negative) << 63) | magnitude)
}

// This reference path averages the full group independently of the
// learned coordinates.
pub(super) fn project(
    input: &[SignedPermOp],
    output: &[SignedPermOp],
    w: &DenseMatrix,
) -> Result<DenseMatrix> {
    let cols = input[0].perm.len();
    let rows = output[0].perm.len();
    check_workspace(rows, cols, 3)?;
    check_matrix(w, rows, cols)?;
    let mut answer = DenseMatrix::zeros(rows, cols);
    let mut visited = vec![false; rows * cols];
    let mut samples = Vec::with_capacity(input.len());
    for idx in 0..visited.len() {
        if visited[idx] {
            continue;
        }
        let (i, j) = (idx / cols, idx % cols);
        samples.clear();
        let mut vanishes = false;
        for (a, b) in input.iter().zip(output) {
            let (r, c) = (b.perm[i], a.perm[j]);
            let sign = f64::from(b.signs[i] * a.signs[j]);
            let value = w.get(r, c);
            visited[r * cols + c] = true;
            vanishes |= r == i && c == j && sign < 0.;
            samples.push((r, c, sign, value));
        }
        if vanishes {
            continue;
        }
        let avg = mean(&samples);
        if !avg.is_finite() {
            return Err(invalid("non-finite Reynolds projection"));
        }
        for &(r, c, s, _) in &samples {
            answer.set(r, c, s * avg);
        }
    }
    Ok(answer)
}
