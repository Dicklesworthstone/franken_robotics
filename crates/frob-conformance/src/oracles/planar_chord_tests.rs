//! Tests of the planar chord against hand values and against itself in another form (`BD-033`).

use std::f64::consts::{PI, TAU};

use frob_core::qty::{Angle, AngularVelocity, Time, Velocity};
use fs_math::det;

use super::planar_chord::*;
use super::planar_chord_planted::{no_sinc_drive, threshold_branch_drive};

/// (cos 32, sin 32) from 60-digit arithmetic, rounded to doubles.
const AT_32: [f64; 2] = [0.834_223_360_506_510_2, 0.551_426_681_241_690_6];

fn pose_after(heading: f64, v: f64, omega: f64, dt: f64, steps: u32) -> Pose {
    (0..steps).fold(Pose::at_origin(Angle::new(heading)), |pose, _| {
        chord_step(
            pose,
            Velocity::new(v),
            AngularVelocity::new(omega),
            Time::new(dt),
        )
    })
}

fn assert_close(a: [f64; 2], b: [f64; 2], what: &str) {
    let off = distance(a, b);
    assert!(
        off <= TOLERANCE_M,
        "{what}: {a:?} is {off:e} m from {b:?}, allowed {TOLERANCE_M:e} m"
    );
}

#[test]
fn chord_half_turn_is_two_over_pi() {
    // An arc of length 1 through half a turn has radius 1/pi, so its chord is one diameter.
    let hand = [0.0, 2.0 / PI];
    assert_close(HALF_TURN.one_shot().position(), hand, "half turn, one step");
    assert_close(
        HALF_TURN.stepped().position(),
        hand,
        "half turn, four steps",
    );
}

#[test]
fn chord_straight_at_headings() {
    // cos and sin of 10^6 rad from 60-digit arithmetic; the others are exact or stated above.
    let hand = [
        [1.0, 0.0],
        [0.0, 1.0],
        AT_32,
        [0.936_752_127_533_144_7, -0.349_993_502_171_292_95],
    ];
    for (run, hand) in STRAIGHT.iter().zip(hand) {
        assert_close(run.stepped().position(), hand, run.name);
        assert_close(run.one_shot().position(), hand, run.name);
    }
}

#[test]
fn chord_near_zero_curvature_400_steps() {
    let end = NEAR_STRAIGHT.stepped().position();
    assert_close(end, AT_32, "near-straight");
    // The mean wheel speed is 1 + 3e-13 m/s, so the base travels that far in one second.
    let norm = distance(end, [0.0, 0.0]);
    assert!(
        (norm - (1.0 + 3.0e-13)).abs() <= TOLERANCE_M,
        "norm {norm:.17}"
    );
}

#[test]
fn chord_wrapped_equals_unwrapped() {
    assert_close(
        NEAR_STRAIGHT.stepped().position(),
        NEAR_STRAIGHT_WRAPPED.stepped().position(),
        "32 rad against 32 - 10 pi rad",
    );
    assert_eq!(NEAR_STRAIGHT.stepped().heading.turns(), 5);
    assert_eq!(NEAR_STRAIGHT_WRAPPED.stepped().heading.turns(), 0);
}

#[test]
fn chord_incremental_equals_one_shot() {
    let (many, one) = (ARC.stepped(), ARC.one_shot());
    assert_close(many.position(), one.position(), "800 steps against one");
    // Radius 2 m, one radian: (2 sin 1, 2 - 2 cos 1).
    assert_close(
        one.position(),
        [1.682_941_969_615_793, 0.919_395_388_263_720_6],
        "one step against the hand value",
    );
    assert!((many.heading.since(one.heading)).value().abs() <= 1e-13);
}

#[test]
fn sinc_series_matches_quotient_at_switch() {
    for x in [SINC_SERIES_LIMIT, -SINC_SERIES_LIMIT] {
        let quotient = det::sin(x) / x;
        assert!(
            (sinc(x) - quotient).abs() <= f64::EPSILON / 2.0,
            "{:e} against {quotient:e}",
            sinc(x)
        );
    }
    assert_eq!(sinc(0.0), 1.0);
}

#[test]
fn heading_increment_not_absorbed() {
    let start = Heading::new(Angle::new(32.0));
    let delta = 3.0e-15;
    let end = (0..400).fold(start, |h, _| h.turned(Angle::new(delta)));
    let turned = end.since(start).value();
    // Each step rounds both components by at most 2^-54, so 400 steps can miss 3.1e-14 rad.
    assert!((turned - 1.2e-12).abs() <= 5.0e-14, "turned {turned:e} rad");
    let raw = (0..400).fold(32.0_f64, |h, _| h + delta);
    assert_eq!(raw, 32.0, "a plain angle loses every increment");
}

#[test]
fn whole_turns_are_counted() {
    for (angle, turns) in [
        (0.0, 0),
        (3.0, 0),
        (3.2, 1),
        (-3.2, -1),
        (32.0, 5),
        (1.0e6, 159_155),
    ] {
        let heading = Heading::new(Angle::new(angle));
        assert_eq!(heading.turns(), turns, "{angle} rad");
        assert!(
            (heading.angle().value() - angle).abs() <= 1e-9,
            "{angle} rad"
        );
    }
    // Small steps through several turns, forwards and back, and one step of several turns.
    let start = Heading::new(Angle::new(1.0));
    let forward = (0..1000).fold(start, |h, _| h.turned(Angle::new(0.05)));
    assert!((forward.since(start).value() - 50.0).abs() <= 1e-11);
    assert_eq!(forward.turns(), 8);
    let back = (0..1000).fold(forward, |h, _| h.turned(Angle::new(-0.05)));
    assert!(back.since(start).value().abs() <= 1e-11);
    assert_eq!(back.turns(), 0);
    let jump = start.turned(Angle::new(-7.25 * TAU));
    assert!((jump.since(start).value() + 7.25 * TAU).abs() <= 1e-12);
}

#[test]
fn displacement_follows_the_symmetries_of_rolling() {
    for (v, omega, dt) in [(1.0, 0.7, 0.01), (-0.4, 3.0, 0.02), (2.0, 1.2e-12, 0.0025)] {
        let base = pose_after(0.3, v, omega, dt, 50);
        // Turning the start by phi turns the displacement by phi.
        for phi in [0.5, -2.0, 20.0 * PI] {
            let [x, y] = base.position();
            let (sin, cos) = det::sin_cos(phi);
            assert_close(
                pose_after(0.3 + phi, v, omega, dt, 50).position(),
                [cos * x - sin * y, sin * x + cos * y],
                "rotated start",
            );
        }
        // Twice as fast for half as long covers the same path.
        assert_close(
            pose_after(0.3, 2.0 * v, 2.0 * omega, dt / 2.0, 50).position(),
            base.position(),
            "twice the speed",
        );
        // Reversed wheels bring the base back.
        let back = (0..50).fold(base, |pose, _| {
            chord_step(
                pose,
                Velocity::new(-v),
                AngularVelocity::new(-omega),
                Time::new(dt),
            )
        });
        assert_close(back.position(), [0.0, 0.0], "reversed wheels");
    }
}

#[test]
fn the_formula_passes_its_own_families_twice_with_the_same_bits() {
    let first = compare_families(|run| run.stepped().position());
    let second = compare_families(|run| run.stepped().position());
    for (a, b) in first.iter().zip(&second) {
        assert!(a.agrees(), "{a:?}");
        assert_eq!(a.worst_m.to_bits(), b.worst_m.to_bits(), "{}", a.name);
    }
}

#[test]
fn planted_threshold_branch_returns_zero() {
    assert_eq!(threshold_branch_drive(&NEAR_STRAIGHT), [0.0, 0.0]);
    let [straight, near_straight, wrapped, incremental] = compare_families(threshold_branch_drive);
    assert!(!near_straight.agrees() && (near_straight.worst_m - 1.0).abs() < 1e-9);
    assert!(!wrapped.agrees(), "{wrapped:?}");
    // The defect shows only near zero curvature: the other two families cannot find it.
    assert!(straight.agrees() && incremental.agrees());
}

#[test]
fn planted_no_sinc_fails_half_turn() {
    assert_close(
        no_sinc_drive(&HALF_TURN),
        [0.0, 1.0],
        "half turn without sinc",
    );
    let [_, near_straight, _, incremental] = compare_families(no_sinc_drive);
    assert!(!incremental.agrees(), "{incremental:?}");
    assert!(near_straight.agrees(), "{near_straight:?}");
}

#[test]
fn a_run_that_is_not_a_number_never_agrees() {
    for broken in [[f64::NAN, 0.0], [0.0, f64::INFINITY]] {
        for family in compare_families(|_| broken) {
            assert!(!family.agrees(), "{family:?}");
        }
    }
}

#[test]
fn the_formula_names_no_simulator() {
    // The oracle must stay independent of the routine it judges.
    let source = include_str!("planar_chord.rs");
    let code = source.lines().filter(|l| !l.trim_start().starts_with("//"));
    for line in code {
        assert!(
            !line.contains("fs_mbd") && !line.contains("frob_fsim"),
            "{line}"
        );
    }
}
