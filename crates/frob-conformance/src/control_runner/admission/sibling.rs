//! Referee rows that judge what `frob-fsim`'s built `admission` test measured of a FrankenSim routine.

use std::env;

use frob_core::testkit::CmpOp;

use super::{prebuilt, test_output};
use crate::admission::MeasuredEntry;
use crate::admission::report::{first_missed, read};
use crate::tiers::{Measured, Outcome};

const BINARY: &str = "FROB_ADMISSION_TEST_BIN";

/// The outcome that `judge` draws from the report of `gate` in the output of `tests`: one
/// test by its full name, or every test of a module, such as `int_fsim_02::`.
pub(super) fn with_report(
    gate: &str,
    tests: &str,
    judge: impl FnOnce(&[MeasuredEntry]) -> Outcome,
) -> Outcome {
    if env::var_os(BINARY).is_none() {
        return Outcome::Obligation {
            reason: format!("Need {BINARY}, the built `admission` test of frob-fsim"),
        };
    }
    let output = if tests.ends_with("::") {
        module_output(tests)
    } else {
        test_output(BINARY, tests)
    };
    match output.and_then(|output| read(&output, gate).map_err(|e| e.to_string())) {
        Ok(measured) => judge(&measured),
        Err(detail) => Outcome::fail(detail),
    }
}

/// Pass when every measured value of `gate` meets its threshold.
pub(super) fn all_thresholds(gate: &str, tests: &str) -> Outcome {
    with_report(gate, tests, |measured| {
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

/// What the tests under `prefix` printed, when there is at least one and all of them ran and passed.
fn module_output(prefix: &str) -> Result<String, String> {
    let out = prebuilt(BINARY)?
        .args([prefix, "--format=pretty", "--color=never", "--show-output"])
        .output()
        .map_err(|e| format!("{BINARY}: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() || !all_passed(&stdout, prefix) {
        return Err(format!(
            "{prefix}: {}, {stdout} {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(stdout.into_owned())
}

/// One result line that reports no failure and no ignored test, and as many passes as tests under `prefix`.
fn all_passed(stdout: &str, prefix: &str) -> bool {
    let passed = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("test ")?.strip_suffix(" ... ok"))
        .filter(|name| name.starts_with(prefix))
        .count();
    let mut results = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("test result: "));
    passed > 0
        && results.next().is_some_and(|line| {
            line.starts_with(&format!("ok. {passed} passed; 0 failed; 0 ignored;"))
        })
        && results.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::all_passed;

    #[test]
    fn a_module_counts_only_when_every_test_of_it_ran() {
        let output = |tests: &str, result: &str| {
            format!("\nrunning 2 tests\n{tests}\ntest result: {result}\n")
        };
        let both = "test int_fsim_02::a ... ok\ntest int_fsim_02::b ... ok\n";
        let clean =
            "ok. 2 passed; 0 failed; 0 ignored; 0 measured; 28 filtered out; finished in 0.1s";
        assert!(all_passed(&output(both, clean), "int_fsim_02::"));
        for (tests, result) in [
            (
                both,
                "ok. 1 passed; 0 failed; 1 ignored; 0 measured; 28 filtered out",
            ),
            (both, "FAILED. 1 passed; 1 failed; 0 ignored; 0 measured"),
            (
                "",
                "ok. 0 passed; 0 failed; 0 ignored; 0 measured; 30 filtered out",
            ),
        ] {
            assert!(
                !all_passed(&output(tests, result), "int_fsim_02::"),
                "{result}"
            );
        }
        assert!(!all_passed(&output(both, clean), "int_fsim_03::"));
        assert!(!all_passed(&output(both, clean).repeat(2), "int_fsim_02::"));
    }
}
