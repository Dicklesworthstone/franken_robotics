//! Calibrated reality-band envelope wrapping typed `frob_core::qty::Ratio` margins (`RCB-09`).

use frob_core::auth::NoAuthorization;
use frob_core::qty::Ratio;

use crate::GroundResult;

/// Calibrated sim-to-real prediction band (always `EvidenceClass::Estimated`, never `Certified`).
#[derive(Debug, Clone, PartialEq)]
pub struct RealityBand {
    pub stratum: String,
    pub half_width: Ratio,
    pub sample_count: usize,
    pub active: bool,
    pub authorization: NoAuthorization,
}

impl RealityBand {
    /// Construct an uncalibrated `reality: no-claim` band.
    #[must_use]
    pub fn uncalibrated(stratum: impl Into<String>) -> GroundResult<Self> {
        GroundResult::estimated(
            Self {
                stratum: stratum.into(),
                half_width: Ratio::new(0.0),
                sample_count: 0,
                active: false,
                authorization: NoAuthorization::VALUE,
            },
            &[],
        )
    }

    /// Construct a calibrated band from verified sample count and typed `Ratio` half-width.
    #[must_use]
    pub fn calibrated(
        stratum: impl Into<String>,
        half_width: Ratio,
        sample_count: usize,
    ) -> GroundResult<Self> {
        GroundResult::estimated(
            Self {
                stratum: stratum.into(),
                half_width: Ratio::new(half_width.value().abs()),
                sample_count,
                active: sample_count > 0,
                authorization: NoAuthorization::VALUE,
            },
            &[],
        )
    }
}
