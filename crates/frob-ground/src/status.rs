//! Ground calibration health & shift-abstention status (`RCB-09`, `RCB-17`).

use crate::GroundResult;

/// Coarse operational calibration state of a robot-environment stratum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CalibrationStatus {
    UncalibratedNoClaim,
    CalibratedEstimated,
    ShiftAbstainedNoClaim,
}

/// Derive calibration status from sample count and whether the conformal martingale tripped.
#[must_use]
pub fn evaluate_calibration_status(
    sample_count: usize,
    martingale_tripped: bool,
) -> GroundResult<CalibrationStatus> {
    let status = if martingale_tripped {
        CalibrationStatus::ShiftAbstainedNoClaim
    } else if sample_count == 0 {
        CalibrationStatus::UncalibratedNoClaim
    } else {
        CalibrationStatus::CalibratedEstimated
    };
    GroundResult::estimated(status, &[])
}
