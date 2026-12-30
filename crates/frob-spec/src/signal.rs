//! What a requirement can speak of: a fixed list of quantities of a run, each with its unit.

use crate::eval::Sample;
use crate::unit::{
    ANGLE, COUNT, LENGTH, SHARE, SPEED, TEMPERATURE, TIME, TURN_RATE, Unit, VOLTAGE,
};
use std::f64::consts::PI;

/// How a signal behaves between two steps of the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Changes by no more than a bound that comes with every value.
    Sampled,
    /// The engine holds it constant over a step, so the value of a step is the whole truth about that step.
    Interval,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Signal {
    pub name: &'static str,
    pub unit: Unit,
    pub kind: Kind,
    pub least: f64,
    pub most: f64,
    pub what: &'static str,
    /// What a run would need to have this signal, for one that no run has yet.
    pub needs: Option<&'static str>,
    /// What a robot has to have for it, for one that not every robot has.
    pub from: Option<&'static str>,
}

const ANY: f64 = f64::INFINITY;
/// What a robot needs for a statement about its motors, and for one about its battery.
pub const MOTORS: &str = "a motor card for every driven joint";
pub const BATTERY: &str = "a battery card, and a motor card for every driven joint";

const fn sampled(
    name: &'static str,
    unit: Unit,
    [least, most]: [f64; 2],
    what: &'static str,
) -> Signal {
    Signal {
        name,
        unit,
        kind: Kind::Sampled,
        least,
        most,
        what,
        needs: None,
        from: None,
    }
}

const fn interval(
    name: &'static str,
    unit: Unit,
    [least, most]: [f64; 2],
    what: &'static str,
) -> Signal {
    Signal {
        kind: Kind::Interval,
        ..sampled(name, unit, [least, most], what)
    }
}

const fn later(signal: Signal, needs: Option<&'static str>) -> Signal {
    Signal { needs, ..signal }
}

const fn of_a_robot_with(from: &'static str, signal: Signal) -> Signal {
    Signal {
        from: Some(from),
        ..signal
    }
}

pub const SIGNALS: [Signal; 17] = [
    sampled("time", TIME, [0., ANY], "since the start of the run"),
    sampled(
        "body.rise",
        LENGTH,
        [-ANY, ANY],
        "of the body above where it stood at the start",
    ),
    sampled(
        "body.tilt",
        ANGLE,
        [0., PI],
        "between the upright of the body and the vertical",
    ),
    sampled(
        "body.turn",
        ANGLE,
        [0., PI],
        "between the heading of the body and its heading at the start",
    ),
    sampled(
        "body.speed",
        SPEED,
        [0., ANY],
        "of the body along the ground",
    ),
    sampled("body.turn_rate", TURN_RATE, [0., ANY], "of the body"),
    sampled(
        "body.moved",
        LENGTH,
        [0., ANY],
        "along the ground, from where the body stood at the start",
    ),
    later(
        sampled(
            "body.clearance",
            LENGTH,
            [-ANY, ANY],
            "from the lowest point of the body to the ground below it",
        ),
        Some("the height of the ground under the body, which no run reports yet"),
    ),
    sampled(
        "way.gone",
        LENGTH,
        [-ANY, ANY],
        "by the body along the path of the mission",
    ),
    sampled(
        "way.error",
        LENGTH,
        [0., ANY],
        "from the body to the path of the mission",
    ),
    sampled(
        "goal.distance",
        LENGTH,
        [-ANY, ANY],
        "what is left of the path, below zero behind its end",
    ),
    interval(
        "contact.slip",
        SPEED,
        [0., ANY],
        "the fastest sliding of a loaded contact",
    ),
    interval(
        "contact.count",
        COUNT,
        [0., ANY],
        "how many contacts carry load",
    ),
    interval(
        "joint.load",
        SHARE,
        [0., ANY],
        "the largest effort of a joint as a share of its limit; damping of the drive can bring it above",
    ),
    of_a_robot_with(
        MOTORS,
        sampled(
            "winding.temperature",
            TEMPERATURE,
            [-273.15, ANY],
            "of the hottest motor winding",
        ),
    ),
    of_a_robot_with(
        BATTERY,
        interval("bus.voltage", VOLTAGE, [0., ANY], "at the motors"),
    ),
    of_a_robot_with(
        BATTERY,
        sampled(
            "battery.charge",
            SHARE,
            [0., 1.],
            "what is left, as a share of the usable energy",
        ),
    ),
];

/// One value for every signal, in the order of [`SIGNALS`]. `None` is a value that nobody knows.
pub type Reading = [Option<Sample>; SIGNALS.len()];

/// The place of a signal in [`SIGNALS`], or the nearest name.
///
/// # Errors
/// An unknown name.
pub fn find(name: &str) -> Result<usize, &'static str> {
    SIGNALS
        .iter()
        .position(|s| s.name == name)
        .ok_or_else(|| nearest(name, SIGNALS.iter().map(|s| s.name)).unwrap_or(SIGNALS[0].name))
}

/// A name that holds this one, else the one that takes the fewest changes of a letter; the first of several.
pub(crate) fn nearest<'a>(name: &str, all: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    all.min_by_key(|other| {
        let mut row: Vec<usize> = (0..=other.chars().count()).collect();
        for (i, a) in name.chars().enumerate() {
            let mut diagonal = row[0];
            row[0] = i + 1;
            for (j, b) in other.chars().enumerate() {
                let replaced = diagonal + usize::from(a != b);
                diagonal = row[j + 1];
                row[j + 1] = replaced.min(diagonal + 1).min(row[j] + 1);
            }
        }
        (!other.contains(name), row[row.len() - 1])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_name_gets_the_nearest_one() {
        assert_eq!(find("body.tilt"), Ok(2));
        for (wrong, right) in [
            ("body.titl", "body.tilt"),
            ("tilt", "body.tilt"),
            ("goal.distnace", "goal.distance"),
            ("battery", "battery.charge"),
            ("joint.loads", "joint.load"),
            ("way", "way.gone"),
        ] {
            assert_eq!(find(wrong), Err(right), "{wrong}");
        }
    }

    #[test]
    fn every_signal_has_its_own_name_and_a_domain() {
        for (i, s) in SIGNALS.iter().enumerate() {
            assert_eq!(find(s.name), Ok(i));
            assert!(s.least < s.most && !s.what.is_empty(), "{}", s.name);
        }
    }
}
