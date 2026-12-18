//! Autonomous limit-cycle phase-source guard (`FROB-REF-802`, `N22c-36`).

use frob_core::auth::NoAuthorization;
use frob_core::refusal::{Refusal, RefusalCode, Repair, RetryPolicy};

/// Physical origin of periodic timing for an orbit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhaseSource {
    /// Externally time-forced orbit with a known fixed forcing period `T`.
    ExternallyDriven,
    /// Autonomous limit cycle with time-translation invariance (trivial unit multiplier `1`).
    AutonomousLimitCycle,
}

/// Requested Floquet shooting method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShootingMethod {
    /// Fixed-period stroboscopic map (valid ONLY for externally driven orbits).
    StroboscopicFixedPeriod,
    /// Transverse Poincaré section map removing the neutral phase direction.
    TransversePoincareSection,
}

/// Verified transverse stability summary for a planar autonomous limit cycle.
#[derive(Debug, Clone, PartialEq)]
pub struct AutonomousSectionReport {
    pub phase_source: PhaseSource,
    pub method: ShootingMethod,
    pub transverse_multiplier: f64,
    pub orbitally_stable: bool,
    pub no_auth: NoAuthorization,
}

/// Evaluate stability of a planar limit cycle with radial contraction rate `mu` and period `2*pi`,
/// failing closed with `FROB-REF-802` if fixed-period stroboscopic shooting is requested on an
/// autonomous limit cycle (`N22c-36:stroboscopic_on_autonomous_loop`).
#[allow(clippy::result_large_err)]
pub fn evaluate_orbit_stability(
    phase_source: PhaseSource,
    method: ShootingMethod,
    radial_contraction_mu: f64,
) -> Result<AutonomousSectionReport, Refusal> {
    if !radial_contraction_mu.is_finite() {
        return Err(Refusal::new(
            RefusalCode::FrobRef802,
            "radial contraction parameter mu must be finite",
            "/gait/autonomous/radial_contraction_mu",
            format!("{radial_contraction_mu}"),
            "finite f64",
            "1/s",
            RetryPolicy::Never,
            vec![Repair::new("provide finite radial contraction rate mu")],
        ));
    }

    if phase_source == PhaseSource::AutonomousLimitCycle
        && method == ShootingMethod::StroboscopicFixedPeriod
    {
        return Err(Refusal::new(
            RefusalCode::FrobRef802,
            "fixed-period stroboscopic shooting is invalid on an autonomous limit cycle (trivial unit multiplier induces false fold det(I - M) = 0)",
            "/gait/autonomous/phase_source",
            "ShootingMethod::StroboscopicFixedPeriod on AutonomousLimitCycle",
            "ShootingMethod::TransversePoincareSection",
            "phase-source",
            RetryPolicy::Never,
            vec![Repair::new(
                "switch shooting method to TransversePoincareSection",
            )],
        ));
    }

    let transverse_multiplier = (-2.0 * std::f64::consts::PI * radial_contraction_mu).exp();
    Ok(AutonomousSectionReport {
        phase_source,
        method,
        transverse_multiplier,
        orbitally_stable: transverse_multiplier < 1.0,
        no_auth: NoAuthorization::VALUE,
    })
}
