//! `INT-FSIM-05` rows (`BD-033`): the independent chord formula on the host, and FrankenSim's planar
//! drive on the referee through `frob-fsim`'s built `admission` test.

use frob_core::testkit::CmpOp;

use super::sibling::{all_thresholds, with_report};
use crate::admission::planar_drive::GATE;
use crate::oracles::planar_chord::{
    HALF_TURN, NEAR_STRAIGHT, TOLERANCE_M, compare_families, distance,
};
use crate::tiers::{Budget, Entry, Measured, Milestone, Outcome, Site, Tier};

/// The test that prints the report.
const REPORT: &str = "int_fsim_05::sibling_planar_drive_four_families";

/// The independent formula, step by step against one step, in the four families. Returns the largest
/// error in metres.
pub(super) fn chords() -> Result<f64, String> {
    let families = compare_families(|run| run.stepped().position());
    match families.iter().find(|family| !family.agrees()) {
        None => Ok(families.iter().map(|f| f.worst_m).fold(0.0, f64::max)),
        Some(family) => Err(format!("{} differs by {:e} m", family.name, family.worst_m)),
    }
}

/// Pass when `error_m` is at most `tolerance_m`.
fn within(name: &str, error_m: f64, tolerance_m: f64) -> Outcome {
    if error_m > tolerance_m || error_m.is_nan() {
        return Outcome::fail(format!("{name} = {error_m:e} m, over {tolerance_m:e} m"));
    }
    Outcome::pass(Measured::bounded(
        name,
        format!("{error_m:e}"),
        "m",
        CmpOp::Le,
        format!("{tolerance_m:e}"),
        true,
    ))
}

#[cfg_attr(
    not(any(test, feature = "gauntlet-mutations")),
    expect(dead_code, reason = "only the rows in `hand` use it")
)]
pub(super) fn formula() -> Outcome {
    match chords() {
        Ok(worst) => within("planar_chord_worst_family_err", worst, TOLERANCE_M),
        Err(detail) => Outcome::fail(detail),
    }
}

/// Every threshold of the gate, by the sibling's routine.
#[cfg_attr(
    not(any(test, feature = "gauntlet-mutations")),
    expect(dead_code, reason = "only the rows in `hand` use it")
)]
pub(super) fn sibling() -> Outcome {
    all_thresholds(GATE, REPORT)
}

/// The near-straight run alone, by the sibling's routine.
fn sibling_near_straight(tolerance_m: f64) -> Outcome {
    with_report(GATE, REPORT, |measured| {
        let error = measured
            .iter()
            .find(|m| m.name == "near_straight_err_m")
            .and_then(|m| m.value);
        match error {
            Some(value) => within(
                "planar_drive_near_straight_err",
                value.as_f64(),
                tolerance_m,
            ),
            None => Outcome::fail("the report has no `near_straight_err_m`"),
        }
    })
}

/// Where one metre of path through half a turn ends. `NC-2871` leaves out sinc.
fn half_turn() -> [f64; 2] {
    #[cfg(feature = "planted")]
    if crate::planted::is_active("nc-2871") {
        return crate::oracles::planar_chord_planted::no_sinc_drive(&HALF_TURN);
    }
    HALF_TURN.one_shot().position()
}

fn chord_of_half_turn(got: [f64; 2]) -> Outcome {
    let want = [0.0, std::f64::consts::FRAC_2_PI];
    match within("ka776_chord_err", distance(got, want), TOLERANCE_M) {
        Outcome::Fail { .. } => Outcome::fail(format!(
            "KA-776 failed: the base ends at ({:.9}, {:.9}) m, expected ({:.9}, {:.9}) m",
            got[0], got[1], want[0], want[1]
        )),
        pass => pass,
    }
}

/// The known answers of the gate. Their expected values are typed from the derivation pages.
pub(super) fn known_answers(entries: &mut Vec<Entry>) {
    let near_straight = Entry {
        id: "ka:KA-775@host",
        tier: Tier::G1KnownAnswers,
        site: Site::Host,
        gates: &["INT-FSIM-05"],
        controls: &["NC-2799"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: |_| {
            let one_metre_along_32_rad = [0.834_223_360_506_510_2, 0.551_426_681_241_690_6];
            let got = NEAR_STRAIGHT.stepped().position();
            within(
                "ka775_displacement_err",
                distance(got, one_metre_along_32_rad),
                TOLERANCE_M,
            )
        },
    };
    entries.extend([
        near_straight,
        Entry {
            id: "ka:KA-775@referee",
            site: Site::Referee,
            run: |_| sibling_near_straight(TOLERANCE_M),
            ..near_straight
        },
        // The report itself, with the wider tolerance of its row. It names the sibling's routine, so
        // only the sibling can answer it.
        Entry {
            id: "ka:KA-003@host",
            run: |_| sibling_near_straight(1e-9),
            ..near_straight
        },
        Entry {
            id: "ka:KA-776@host",
            controls: &["NC-2871"],
            run: |_| chord_of_half_turn(half_turn()),
            ..near_straight
        },
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control_runner::Controls;
    use crate::oracles::planar_chord_planted::no_sinc_drive;

    /// The registered text is what the row prints when sinc is left out.
    #[test]
    fn half_turn_without_sinc_fails_as_registered() {
        assert!(matches!(
            chord_of_half_turn(half_turn()),
            Outcome::Pass { .. }
        ));
        let Outcome::Fail { first_diff, .. } = chord_of_half_turn(no_sinc_drive(&HALF_TURN)) else {
            panic!("the arc is not its own chord");
        };
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (controls, _) = Controls::load(&root).expect("controls");
        let row = controls.get("NC-2871").expect("control");
        assert_eq!(
            row.expect,
            format!("entry ka:KA-776@host [host]: fail diff={first_diff}")
        );
    }
}
