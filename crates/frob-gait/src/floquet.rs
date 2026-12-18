//! Full isotypic Floquet monodromy assembly (`PO-GAIT-01`, `N22a-32`).

use frob_core::auth::NoAuthorization;

/// Stability and completeness verdict for a symmetric gait monodromy analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FloquetVerdict {
    /// Both `Fix(K)` and antisymmetric isotypic blocks assembled; all multiplier magnitudes `< 1`.
    AsymptoticallyStable,
    /// Complete assembly detected at least one multiplier magnitude `>= 1`.
    Unstable,
    /// Antisymmetric isotypic block omitted (`PO-GAIT-01`); result cannot certify stability.
    IncompleteRestrictedToFixK,
    /// Non-finite or empty block input refused fail-closed.
    InvalidInput,
}

/// Result of assembling a gait monodromy operator across symmetry blocks.
#[derive(Debug, Clone, PartialEq)]
pub struct FloquetReport {
    pub verdict: FloquetVerdict,
    pub max_symmetric_mag: f64,
    pub max_antisymmetric_mag: Option<f64>,
    pub spectral_radius: Option<f64>,
    pub no_auth: NoAuthorization,
}

/// Assemble the full monodromy spectral radius from both the symmetric (`Fix(K)`) and
/// antisymmetric isotypic blocks (`PO-GAIT-01`).
///
/// If `antisymmetric_mags` is `None` or empty, returns [`FloquetVerdict::IncompleteRestrictedToFixK`]
/// rather than falsely reporting stability from `Fix(K)` alone (`N22a-32`).
#[must_use]
pub fn monodromy(symmetric_mags: &[f64], antisymmetric_mags: Option<&[f64]>) -> FloquetReport {
    if symmetric_mags.is_empty() || symmetric_mags.iter().any(|v| !v.is_finite() || *v < 0.0) {
        return FloquetReport {
            verdict: FloquetVerdict::InvalidInput,
            max_symmetric_mag: f64::NAN,
            max_antisymmetric_mag: None,
            spectral_radius: None,
            no_auth: NoAuthorization::VALUE,
        };
    }

    let max_sym = symmetric_mags.iter().copied().fold(0.0_f64, f64::max);

    let Some(anti) = antisymmetric_mags else {
        return FloquetReport {
            verdict: FloquetVerdict::IncompleteRestrictedToFixK,
            max_symmetric_mag: max_sym,
            max_antisymmetric_mag: None,
            spectral_radius: None,
            no_auth: NoAuthorization::VALUE,
        };
    };

    if anti.is_empty() || anti.iter().any(|v| !v.is_finite() || *v < 0.0) {
        return FloquetReport {
            verdict: if anti.is_empty() {
                FloquetVerdict::IncompleteRestrictedToFixK
            } else {
                FloquetVerdict::InvalidInput
            },
            max_symmetric_mag: max_sym,
            max_antisymmetric_mag: None,
            spectral_radius: None,
            no_auth: NoAuthorization::VALUE,
        };
    }

    let max_anti = anti.iter().copied().fold(0.0_f64, f64::max);
    let rho = max_sym.max(max_anti);
    let verdict = if rho < 1.0 {
        FloquetVerdict::AsymptoticallyStable
    } else {
        FloquetVerdict::Unstable
    };

    FloquetReport {
        verdict,
        max_symmetric_mag: max_sym,
        max_antisymmetric_mag: Some(max_anti),
        spectral_radius: Some(rho),
        no_auth: NoAuthorization::VALUE,
    }
}
