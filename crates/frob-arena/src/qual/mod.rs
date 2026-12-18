//! Blinded qualification lane separating discovery/tuning from confirmation data rights
//! (`ADR-ARENA-08`, `GATE-QUAL-01`, `RCB-07D`).

use std::fmt;

use frob_core::auth::NoAuthorization;

use crate::registry::SplitPartition;
use crate::scorecard::Scorecard;

/// Blinded qualification decision enforcing `ADR-ARENA-08` and `GATE-QUAL-01`.
#[derive(Debug, Clone, PartialEq)]
pub struct QualificationVerdict {
    pub qualified: bool,
    pub confirmed_pass_rate: f64,
    pub required_pass_rate: f64,
    pub authorization: NoAuthorization,
}

/// Refusals emitted by the blinded qualification gate when non-held-out rows leak into confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QualificationError {
    NonHeldOutRowLeakage {
        task_name: String,
        split: SplitPartition,
    },
    EmptyScorecard,
    InvalidThreshold,
}

impl fmt::Display for QualificationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonHeldOutRowLeakage { task_name, split } => write!(
                f,
                "GATE-QUAL-01 refusal: task `{task_name}` from non-held-out split {split:?} leaked into confirmation lane"
            ),
            Self::EmptyScorecard => {
                f.write_str("GATE-QUAL-01 refusal: empty confirmation scorecard")
            }
            Self::InvalidThreshold => {
                f.write_str("GATE-QUAL-01 refusal: required_pass_rate must lie in (0, 1]")
            }
        }
    }
}

impl std::error::Error for QualificationError {}

/// Execute the blinded confirmation qualification gate (`GATE-QUAL-01`): rejects any scorecard
/// containing `Train` or `Tune` split rows and evaluates `aggregate_pass_rate >= required_pass_rate`.
pub fn evaluate_blinded_qualification(
    scorecard: &Scorecard,
    required_pass_rate: f64,
) -> Result<QualificationVerdict, QualificationError> {
    if !required_pass_rate.is_finite() || required_pass_rate <= 0.0 || required_pass_rate > 1.0 {
        return Err(QualificationError::InvalidThreshold);
    }
    if scorecard.rows.is_empty() || scorecard.total_episodes == 0 {
        return Err(QualificationError::EmptyScorecard);
    }
    for row in &scorecard.rows {
        if row.split != SplitPartition::ConfirmHeldOut {
            return Err(QualificationError::NonHeldOutRowLeakage {
                task_name: row.task_name.clone(),
                split: row.split,
            });
        }
    }
    Ok(QualificationVerdict {
        qualified: scorecard.aggregate_pass_rate + 1e-12 >= required_pass_rate,
        confirmed_pass_rate: scorecard.aggregate_pass_rate,
        required_pass_rate,
        authorization: NoAuthorization::VALUE,
    })
}
