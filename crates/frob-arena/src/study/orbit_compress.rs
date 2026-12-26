#![forbid(unsafe_code)]

//! Lever M18: Equivariant Orbit-Space Workload Compression (Burnside / Orbit-Stabilizer
//! Theorem) with Runtime Equivariance Defect Bypass (`delta_sym > 1e-11`, `RCB-19` AC1/AC3).
//!
//! Compresses `C_2` (2x) and `D_2` (4x) or `D_n` (`2n`x) symmetric evaluation suites down
//! to canonical orbit representatives weighted by `|O(x)| = |G| / |Stab_G(x)|`, achieving
//! exact (`< 1e-12`) weighted mean equivalence while automatically falling back to full
//! uncompressed evaluation whenever asymmetric perturbation induces `delta_sym > 1e-11`.
//! Determinism class D0; zero `unsafe`; zero `serde`; zero stdout/stderr (L-7).

use frob_core::canon::Int;
use std::collections::BTreeMap;

/// Equivariance defect threshold above which orbit compression automatically bypasses (`RCB-19` AC1).
pub const MAX_EQUIVARIANCE_DEFECT: f64 = 1.0e-11;

/// Execution mode selected by the orbit compressor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrbitCompressionMode {
    /// Symmetry verified (`delta_sym <= 1e-11`): only canonical orbit representatives evaluated.
    OrbitCompressed,
    /// Symmetry broken (`delta_sym > 1e-11`): bypassed to full dense evaluation.
    OrbitCompressionBypass,
}

/// One canonical orbit representative and its Burnside / Orbit-Stabilizer multiplicity `|O(x)|`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrbitRepresentative {
    pub canonical_key: String,
    pub representative_index: usize,
    pub orbit_weight: usize,
}

/// Result of compressing and evaluating a workload under finite group action `G`.
#[derive(Debug, Clone, PartialEq)]
pub struct OrbitEvalSummary {
    pub mode: OrbitCompressionMode,
    pub full_rollouts: usize,
    pub executed_rollouts: usize,
    pub compression_ratio: f64,
    pub max_equivariance_defect: f64,
    pub weighted_mean: f64,
}

/// Partition workload items by canonical orbit key and compute exact Burnside multiplicities.
#[must_use]
pub fn partition_orbits(canonical_keys: &[String]) -> Vec<OrbitRepresentative> {
    let mut map: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for (idx, key) in canonical_keys.iter().enumerate() {
        map.entry(key.as_str())
            .and_modify(|(_, count)| *count += 1)
            .or_insert((idx, 1));
    }
    map.into_iter()
        .map(
            |(k, (representative_index, orbit_weight))| OrbitRepresentative {
                canonical_key: k.to_owned(),
                representative_index,
                orbit_weight,
            },
        )
        .collect()
}

/// Accumulate exact multiples of 2^-1074 so that grouping and reordering
/// identical scores cannot affect the mean, even across cancellation.
fn weighted_mean(samples: impl Iterator<Item = (f64, usize)>, count: usize) -> Option<f64> {
    const HIDDEN_BIT: u64 = 1 << 52;
    let mut bins = BTreeMap::<usize, i128>::new();
    for (score, weight) in samples {
        if !score.is_finite() {
            return None;
        }
        let bits = score.to_bits();
        let exponent = ((bits >> 52) & 0x7ff) as usize;
        let fraction = bits & (HIDDEN_BIT - 1);
        let significand = if exponent == 0 {
            fraction
        } else {
            fraction | HIDDEN_BIT
        };
        // Each bin sums at most count (< 2^64) terms of at most 53 bits.
        // Subnormals share the smallest normal exponent without its hidden bit.
        let term = i128::from(significand) * weight as i128;
        let bin = bins.entry(exponent.saturating_sub(1)).or_default();
        *bin += if score.is_sign_negative() {
            -term
        } else {
            term
        };
    }
    let sum = bins.into_iter().fold(Int::zero(), |sum, (shift, bin)| {
        &sum + &Int::from(bin).times_pow2(shift)
    });

    // Find the spacing of adjacent floats here, in units of 2^-1074.
    // Compare the original sum to their midpoint to avoid double rounding.
    let magnitude = sum.abs();
    let (units, _) = magnitude.div_rem(&Int::from(count as u64))?;
    let shift = units.bit_len().saturating_sub(53);
    let lower = units.trunc_pow2(shift).magnitude_u64()?;
    let midpoint = Int::from((2 * u128::from(lower) + 1) * count as u128).times_pow2(shift);
    let twice = magnitude.times_pow2(1);
    let round_up = twice > midpoint || (twice == midpoint && lower & 1 != 0);
    // Adding the hidden bit supplies the exponent bias offset for normals.
    // A carry from rounding advances the exponent by one.
    let bits = ((shift as u64) << 52) + lower + u64::from(round_up);
    let sign = u64::from(sum.is_negative()) << 63;
    Some(f64::from_bits(sign | bits))
}

/// Evaluate a workload using Burnside orbit compression when `equivariance_defect <= 1e-11`,
/// or automatically bypassing to full dense evaluation when `equivariance_defect > 1e-11`.
pub fn evaluate_with_orbit_compression<F>(
    canonical_keys: &[String],
    equivariance_defect: f64,
    mut eval_item: F,
) -> Option<OrbitEvalSummary>
where
    F: FnMut(usize) -> f64,
{
    let n = canonical_keys.len();
    if n == 0 || !equivariance_defect.is_finite() || equivariance_defect < 0.0 {
        return None;
    }

    if equivariance_defect > MAX_EQUIVARIANCE_DEFECT {
        let samples = (0..n).map(|idx| (eval_item(idx), 1));
        return Some(OrbitEvalSummary {
            mode: OrbitCompressionMode::OrbitCompressionBypass,
            full_rollouts: n,
            executed_rollouts: n,
            compression_ratio: 1.0,
            max_equivariance_defect: equivariance_defect,
            weighted_mean: weighted_mean(samples, n)?,
        });
    }

    let reps = partition_orbits(canonical_keys);
    let executed = reps.len();
    let samples = reps
        .into_iter()
        .map(|rep| (eval_item(rep.representative_index), rep.orbit_weight));
    Some(OrbitEvalSummary {
        mode: OrbitCompressionMode::OrbitCompressed,
        full_rollouts: n,
        executed_rollouts: executed,
        compression_ratio: (n as f64) / (executed.max(1) as f64),
        max_equivariance_defect: equivariance_defect,
        weighted_mean: weighted_mean(samples, n)?,
    })
}
