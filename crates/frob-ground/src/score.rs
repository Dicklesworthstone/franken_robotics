//! Reality-gap scoring over typed `frob_core::qty::Ratio` residuals (`RCB-09`).

use frob_core::qty::Ratio;

use crate::GroundResult;

/// Empirical sim-to-real coverage score over a held-out hardware dataset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RealityCoverageScore {
    pub covered_episodes: usize,
    pub total_episodes: usize,
    pub empirical_coverage: Ratio,
}

/// Compute exact empirical coverage ratio wrapped in `GroundResult` (`EvidenceClass::Estimated`).
#[must_use]
pub fn score_coverage(
    covered_episodes: usize,
    total_episodes: usize,
) -> GroundResult<RealityCoverageScore> {
    let cov = if total_episodes == 0 {
        0.0
    } else {
        (covered_episodes.min(total_episodes) as f64) / (total_episodes as f64)
    };
    GroundResult::estimated(
        RealityCoverageScore {
            covered_episodes: covered_episodes.min(total_episodes),
            total_episodes,
            empirical_coverage: Ratio::new(cov),
        },
        &[],
    )
}
