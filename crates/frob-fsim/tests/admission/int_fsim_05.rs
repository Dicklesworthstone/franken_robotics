//! `INT-FSIM-05` (`BD-033`): may `fs_mbd::planar_drive` serve as an oracle for rolling bases?
//!
//! The routine drives the same runs as the independent chord formula. `sibling_planar_drive_four_families`
//! prints what it measured and passes whether or not the routine agrees, because a disagreement is a
//! result to record. The printed line starts with `int-fsim-05 ` and holds the `measured` and
//! `facts_reread` fields of `cargo run -p frob-conformance --example admission -- record --input`.

use frob_core::canon::{self, CanonError, Canonical, Value};
use fs_mbd::planar_drive::{DifferentialDriveStep, PlanarDriveState, step_differential_drive};
use fs_mbd::robot_models::{CatalogRobotModel, kuka_lbr_iiwa7_r800, unitree_g1_29dof};

use frob_core::qty::{Angle, Length, Time, Velocity};

use crate::planar_chord::{
    Family, HALF_TURN, NEAR_STRAIGHT, Run, TOLERANCE_M, compare_families, distance,
};
use crate::planar_chord_planted::{no_sinc_drive, threshold_branch_drive};

const SOURCE_PATH: &str = "../frankensim/crates/fs-mbd/src/planar_drive.rs";
const SOURCE: &str = include_str!("../../../../../frankensim/crates/fs-mbd/src/planar_drive.rs");

/// A slow turn at a large heading, outside the four families. Each increment of 2.5e-11 rad is less
/// than half the spacing of doubles at 10^6 rad. 1 km at 1 m/s.
const SLOW_TURN_FAR_OUT: Run = Run {
    name: "slow turn at 1e6 rad",
    heading: Angle::new(1.0e6),
    left: Velocity::new(1.0 - 2.5e-9),
    right: Velocity::new(1.0 + 2.5e-9),
    track: Length::new(0.5),
    dt: Time::new(1.0 / 400.0),
    steps: 400_000,
};

/// Final position of `run` by FrankenSim's routine.
fn sibling(run: &Run) -> [f64; 2] {
    let step = DifferentialDriveStep {
        left_speed_mps: run.left.value(),
        right_speed_mps: run.right.value(),
        track_width_m: run.track.value(),
        wheel_radius_m: 0.1,
        dt_s: run.dt.value(),
    };
    let mut state = PlanarDriveState {
        x_m: 0.0,
        y_m: 0.0,
        heading_rad: run.heading.value(),
        left_wheel_angle_rad: 0.0,
        right_wheel_angle_rad: 0.0,
    };
    for _ in 0..run.steps {
        state = step_differential_drive(state, step)
            .unwrap_or_else(|e| panic!("{}: the routine refused a valid step: {e}", run.name));
    }
    [state.x_m, state.y_m]
}

/// What one run of the gate found.
struct Report {
    families: [Family; 4],
    near_straight: [f64; 2],
    far_out_m: f64,
}

impl Report {
    fn measure() -> Self {
        Self {
            families: compare_families(sibling),
            near_straight: sibling(&NEAR_STRAIGHT),
            far_out_m: distance(
                sibling(&SLOW_TURN_FAR_OUT),
                SLOW_TURN_FAR_OUT.one_shot().position(),
            ),
        }
    }

    /// The reported defect: both wheels turned and the base stayed exactly where it was.
    fn zero_translation(&self) -> bool {
        self.near_straight == [0.0, 0.0]
    }

    fn agreeing(&self) -> i64 {
        self.families.iter().map(|f| i64::from(f.agrees())).sum()
    }

    fn line(&self) -> String {
        let json = canon::to_canonical(self).expect("the report has only finite numbers");
        format!("int-fsim-05 {}", json.as_str())
    }
}

/// One threshold in the recorder's `measured` form.
struct Threshold<'a> {
    name: &'a str,
    value: Number,
    relation: &'a str,
    threshold: Number,
    unit: &'a str,
}

#[derive(Clone, Copy)]
enum Number {
    Whole(i64),
    Metres(f64),
}

impl Canonical for Number {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        match *self {
            Self::Whole(n) => w.int53(n),
            Self::Metres(x) => w.f64_shortest(x),
        }
    }
}

impl Canonical for Threshold<'_> {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("name", self.name)?;
            o.str("relation", self.relation)?;
            o.member_term("threshold", &self.threshold)?;
            o.str("unit", self.unit)?;
            o.member_term("value", &self.value)
        })
    }
}

struct Fact<'a> {
    fact: &'a str,
    value: String,
}

impl Canonical for Fact<'_> {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        let line = SOURCE
            .lines()
            .position(|l| l.starts_with("pub fn step_differential_drive("))
            .expect("the routine under test is in its source file");
        w.object(|o| {
            o.str("fact", self.fact)?;
            o.str("path", &format!("{SOURCE_PATH}:{}", line + 1))?;
            o.str("value", &self.value)
        })
    }
}

impl Canonical for Report {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        let at_most = |name, worst| Threshold {
            name,
            value: Number::Metres(worst),
            relation: "<=",
            threshold: Number::Metres(TOLERANCE_M),
            unit: "m",
        };
        let [straight, near_straight, wrapped, incremental] = &self.families;
        let measured = [
            at_most("straight_err_m", straight.worst_m),
            at_most("near_straight_err_m", near_straight.worst_m),
            at_most("wrapped_err_m", wrapped.worst_m),
            at_most("incremental_err_m", incremental.worst_m),
            at_most("chord_half_turn_err_m", {
                distance(
                    HALF_TURN.stepped().position(),
                    [0.0, std::f64::consts::FRAC_2_PI],
                )
            }),
            Threshold {
                name: "families_passed_by_sibling",
                value: Number::Whole(self.agreeing()),
                relation: "==",
                threshold: Number::Whole(4),
                unit: "families",
            },
            Threshold {
                name: "zero_translation_reproduces",
                value: Number::Whole(i64::from(self.zero_translation())),
                relation: "==",
                threshold: Number::Whole(0),
                unit: "bool",
            },
        ];
        let at = |[x, y]: [f64; 2]| format!("({x:?}, {y:?}) m");
        let family = |fact, f: &Family| Fact {
            fact,
            value: format!(
                "{}, expected {}, {:?} m apart",
                at(f.got),
                at(f.want),
                f.worst_m
            ),
        };
        let reported = if self.zero_translation() {
            "reproduced"
        } else {
            "changed"
        };
        let facts = [
            Fact {
                fact: "fs-mbd planar_drive near-straight displacement",
                value: at(self.near_straight),
            },
            Fact {
                fact: "fs-mbd planar_drive reported near-straight displacement (0, 0) m",
                value: reported.to_owned(),
            },
            family("fs-mbd planar_drive straight, worst case", straight),
            family(
                "fs-mbd planar_drive near-straight, against the chord",
                near_straight,
            ),
            family(
                "fs-mbd planar_drive near-straight, wrapped against unwrapped heading",
                wrapped,
            ),
            family(
                "fs-mbd planar_drive many steps against one, worst case",
                incremental,
            ),
            Fact {
                fact: "fs-mbd planar_drive error after 1 km at heading 1e6 rad and 1e-8 rad/s",
                value: format!(
                    "{:?} m: the heading is a plain angle, so increments below half its rounding unit are lost",
                    self.far_out_m
                ),
            },
        ];
        w.object(|o| {
            o.array("facts_reread", |a| {
                facts.iter().try_for_each(|f| a.push_term(f))
            })?;
            o.array("measured", |a| {
                measured.iter().try_for_each(|m| a.push_term(m))
            })
        })
    }
}

#[test]
fn sibling_planar_drive_four_families() {
    println!("{}", Report::measure().line());
}

#[test]
fn sibling_zero_translation_flag_recorded() {
    let report = Report::measure();
    let line = report.line();
    let flag = i64::from(report.zero_translation());
    let entry = format!(
        "{{\"name\":\"zero_translation_reproduces\",\"relation\":\"==\",\"threshold\":0,\"unit\":\"bool\",\"value\":{flag}}}"
    );
    assert!(line.contains(&entry), "no {entry} in {line}");
    assert!(
        line.contains("\"fact\":\"fs-mbd planar_drive near-straight displacement\""),
        "{line}"
    );
}

/// `FD-FSIM-11`'s case alone: it fails at every pin where the defect is present.
#[test]
#[ignore = "the four-family test records a disagreement instead of failing; run this one by name"]
fn sibling_planar_drive_near_straight() {
    let got = sibling(&NEAR_STRAIGHT);
    println!(
        "fs-mbd planar_drive near-straight displacement ({:?}, {:?}) m",
        got[0], got[1]
    );
    let want = NEAR_STRAIGHT.stepped().position();
    let off = distance(got, want);
    assert!(
        off <= TOLERANCE_M,
        "fs-mbd returned {got:?}, the chord is {want:?}: {off:e} m apart"
    );
}

#[test]
fn the_comparison_catches_both_planted_defects() {
    let report = |drive: fn(&Run) -> [f64; 2]| Report {
        families: compare_families(drive),
        near_straight: drive(&NEAR_STRAIGHT),
        far_out_m: 0.0,
    };
    let branch = report(threshold_branch_drive);
    assert!(branch.zero_translation());
    assert_eq!(branch.agreeing(), 2, "{:?}", branch.families);
    let no_sinc = report(no_sinc_drive);
    assert!(!no_sinc.zero_translation());
    assert_eq!(no_sinc.agreeing(), 3, "{:?}", no_sinc.families);
}

#[test]
fn catalog_builders_load() {
    let count = |robot: &CatalogRobotModel| (robot.model().link_count(), robot.joints().len());
    let g1 = count(&unitree_g1_29dof().expect("the G1 catalogue model builds"));
    let iiwa7 = count(&kuka_lbr_iiwa7_r800().expect("the iiwa7 catalogue model builds"));
    println!(
        "fs-mbd catalogue: G1 {} links, {} joints; iiwa7 {} links, {} joints",
        g1.0, g1.1, iiwa7.0, iiwa7.1
    );
    // One link per actuated joint and the base. Nothing is claimed about masses here.
    assert_eq!(g1, (30, 29));
    assert_eq!(iiwa7, (8, 7));
}
