//! RC2-13: what `design check` refuses for want of torque or balance also falls in the simulation.
//!
//! Five robots of the two hundred, because the engine is not optimised here. `scripts/e2e/design_check_any.sh` runs
//! all of them with the example `design_check_survey`.
#![cfg(feature = "referee")]
#![forbid(unsafe_code)]

#[path = "design_check_any/survey.rs"]
mod survey;

#[test]
fn a_robot_that_clearly_fails_the_check_loses_its_pose_on_the_slope() {
    let mut clear = 0;
    for index in 0..5 {
        let row = survey::row(survey::SEED, index).unwrap_or_else(|e| panic!("robot {index}: {e}"));
        if row.clear() {
            clear += 1;
            assert!(
                row.lost_at_s.is_some(),
                "it stood for five seconds: {}",
                row.json()
            );
        }
    }
    assert!(clear > 0, "none of the five fails, so nothing was compared");
}
