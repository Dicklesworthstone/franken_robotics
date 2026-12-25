#![forbid(unsafe_code)]

//! Lever M18: Equivariant Orbit-Space Workload Compression (Burnside / Orbit-Stabilizer
//! Theorem) with Runtime Equivariance Defect Bypass (`delta_sym > 1e-11`, `RCB-19` AC1/AC3).
//!
//! Compresses `C_2` (2x) and `D_2` (4x) or `D_n` (`2n`x) symmetric evaluation suites down
//! to canonical orbit representatives weighted by `|O(x)| = |G| / |Stab_G(x)|`, achieving
//! exact (`< 1e-12`) weighted mean equivalence while automatically falling back to full
//! uncompressed evaluation whenever asymmetric perturbation induces `delta_sym > 1e-11`.
//! Determinism class D0; zero `unsafe`; zero `serde`; zero stdout/stderr (L-7).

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

/// Power-of-two rescaling threshold (`2^512 ≈ 1.34e154`): values below this cannot overflow
/// `weighted_sum` for any slice in memory; larger finite values rescale by an exact exponent
/// shift (`2^-512` / `2^512`) so large-scale scores never overflow to `f64::INFINITY`.
const RESCALE_THRESHOLD: f64 = f64::from_bits((1023_u64 + 512) << 52);
const SCALE_DOWN: f64 = f64::from_bits((1023_u64 - 512) << 52);
const SCALE_UP: f64 = RESCALE_THRESHOLD;

fn scale_safe_weighted_mean(samples: &[(f64, usize)], total_weight: usize) -> f64 {
    let max_abs = samples.iter().map(|(v, _)| v.abs()).fold(0.0_f64, f64::max);
    let denom = total_weight as f64;
    if max_abs > RESCALE_THRESHOLD {
        let scaled_sum: f64 = samples
            .iter()
            .map(|&(v, w)| (v * SCALE_DOWN) * (w as f64))
            .sum();
        ((scaled_sum / denom) * SCALE_UP).clamp(-f64::MAX, f64::MAX)
    } else {
        let weighted_sum: f64 = samples.iter().map(|&(v, w)| v * (w as f64)).sum();
        weighted_sum / denom
    }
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
        let mut samples = Vec::with_capacity(n);
        for idx in 0..n {
            let v = eval_item(idx);
            if !v.is_finite() {
                return None;
            }
            samples.push((v, 1usize));
        }
        return Some(OrbitEvalSummary {
            mode: OrbitCompressionMode::OrbitCompressionBypass,
            full_rollouts: n,
            executed_rollouts: n,
            compression_ratio: 1.0,
            max_equivariance_defect: equivariance_defect,
            weighted_mean: scale_safe_weighted_mean(&samples, n),
        });
    }

    let reps = partition_orbits(canonical_keys);
    let mut samples = Vec::with_capacity(reps.len());
    let mut total_weight = 0usize;
    for rep in &reps {
        let v = eval_item(rep.representative_index);
        if !v.is_finite() {
            return None;
        }
        samples.push((v, rep.orbit_weight));
        total_weight += rep.orbit_weight;
    }
    let executed = reps.len();
    Some(OrbitEvalSummary {
        mode: OrbitCompressionMode::OrbitCompressed,
        full_rollouts: n,
        executed_rollouts: executed,
        compression_ratio: (n as f64) / (executed.max(1) as f64),
        max_equivariance_defect: equivariance_defect,
        weighted_mean: scale_safe_weighted_mean(&samples, total_weight),
    })
}
