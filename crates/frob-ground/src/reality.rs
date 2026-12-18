//! `reality:` report line generator enforcing honest `reality: no-claim` everywhere
//! uncalibrated or shift-tripped (`N30a-01`, `ADR-GROUND-08`, `RCB-09`, `RCB-17`).

use frob_core::auth::NoAuthorization;

use crate::GroundResult;
use crate::reality_crc::{RealityMartingaleReport, RealityShiftVerdict};

/// Canonical `reality:` report line payload bound to static `NoAuthorization`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealityReportLine {
    pub line: String,
    pub calibrated: bool,
    pub authorization: NoAuthorization,
}

/// Format an honest `reality:` report line from a Conformal Martingale surveillance report.
#[must_use]
pub fn format_reality_line(report: &RealityMartingaleReport) -> GroundResult<RealityReportLine> {
    let payload = match report.verdict {
        RealityShiftVerdict::ExchangeableCalibrated => RealityReportLine {
            line: format!(
                "reality: calibrated episode={} (Estimated, no-auth)",
                report.episode_index
            ),
            calibrated: true,
            authorization: NoAuthorization::VALUE,
        },
        RealityShiftVerdict::ShiftAbstainNoClaim => RealityReportLine {
            line: format!("reality: {}", report.reality_line),
            calibrated: false,
            authorization: NoAuthorization::VALUE,
        },
    };
    GroundResult::estimated(payload, &[])
}
