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
        let mut sum = 0.0f64;
        for idx in 0..n {
            let v = eval_item(idx);
            if !v.is_finite() {
                return None;
            }
            sum += v;
        }
        return Some(OrbitEvalSummary {
            mode: OrbitCompressionMode::OrbitCompressionBypass,
            full_rollouts: n,
            executed_rollouts: n,
            compression_ratio: 1.0,
            max_equivariance_defect: equivariance_defect,
            weighted_mean: sum / (n as f64),
        });
    }

    let reps = partition_orbits(canonical_keys);
    let mut weighted_sum = 0.0f64;
    let mut total_weight = 0usize;
    for rep in &reps {
        let v = eval_item(rep.representative_index);
        if !v.is_finite() {
            return None;
        }
        weighted_sum += v * (rep.orbit_weight as f64);
        total_weight += rep.orbit_weight;
    }
    let executed = reps.len();
    Some(OrbitEvalSummary {
        mode: OrbitCompressionMode::OrbitCompressed,
        full_rollouts: n,
        executed_rollouts: executed,
        compression_ratio: (n as f64) / (executed.max(1) as f64),
        max_equivariance_defect: equivariance_defect,
        weighted_mean: weighted_sum / (total_weight as f64),
    })
}
