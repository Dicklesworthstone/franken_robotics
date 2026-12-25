//! Referee rows that judge what `frob-fsim`'s built `admission` test measured of a FrankenSim routine.

use std::env;

use frob_core::testkit::CmpOp;

use super::test_output;
use crate::admission::MeasuredEntry;
use crate::admission::report::{first_missed, read};
use crate::tiers::{Measured, Outcome};

const BINARY: &str = "FROB_ADMISSION_TEST_BIN";

/// The outcome that `judge` draws from the report of `gate`, which `test` prints.
pub(super) fn with_report(
    gate: &str,
    test: &str,
    judge: impl FnOnce(&[MeasuredEntry]) -> Outcome,
) -> Outcome {
    if env::var_os(BINARY).is_none() {
        return Outcome::Obligation {
            reason: format!("Need {BINARY}, the built `admission` test of frob-fsim"),
        };
    }
    let report =
        test_output(BINARY, test).and_then(|output| read(&output, gate).map_err(|e| e.to_string()));
    match report {
        Ok(measured) => judge(&measured),
        Err(detail) => Outcome::fail(detail),
    }
}

/// Pass when every measured value of `gate` meets its threshold.
pub(super) fn all_thresholds(gate: &str, test: &str) -> Outcome {
    with_report(gate, test, |measured| {
        if let Some(missed) = first_missed(measured) {
            return Outcome::fail(format!(
                "{gate}: {} = {} {}, needs {} {:e}",
                missed.name,
                missed
                    .value
                    .map_or_else(|| "nothing".to_owned(), |v| format!("{:e}", v.as_f64())),
                missed.unit,
                missed.relation.as_str(),
                missed.threshold.as_f64()
            ));
        }
        let all = measured.len().to_string();
        Outcome::pass(Measured::bounded(
            "sibling_thresholds_met",
            all.clone(),
            "thresholds",
            CmpOp::Eq,
            all,
            true,
        ))
    })
}
