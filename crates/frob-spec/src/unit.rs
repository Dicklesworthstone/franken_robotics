//! Numbers with a unit, as an author writes them in a mission.

use std::f64::consts::PI;

/// A kind of number: the units it may be written in, each with its size in the one that is calculated in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Unit(&'static [(&'static str, f64)]);

/// A unit that ends like another one stands before it.
pub const LENGTH: Unit = Unit(&[("mm", 1e-3), ("cm", 1e-2), ("km", 1e3), ("m", 1.)]);
pub const TIME: Unit = Unit(&[("ms", 1e-3), ("min", 60.), ("h", 3600.), ("s", 1.)]);
pub const MASS: Unit = Unit(&[("kg", 1.), ("g", 1e-3)]);
pub const ANGLE: Unit = Unit(&[("deg", PI / 180.), ("rad", 1.)]);
pub const TURN_RATE: Unit = Unit(&[("deg/s", PI / 180.), ("rad/s", 1.)]);
pub const SPEED: Unit = Unit(&[("km/h", 1. / 3.6), ("m/s", 1.)]);
pub const ACCELERATION: Unit = Unit(&[("m/s2", 1.), ("m/s^2", 1.)]);
pub const POWER: Unit = Unit(&[("kW", 1e3), ("W", 1.)]);
pub const VOLTAGE: Unit = Unit(&[("mV", 1e-3), ("V", 1.)]);
pub const IMPULSE: Unit = Unit(&[("N s", 1.), ("Ns", 1.)]);
/// Degrees Celsius. A difference has the same unit.
pub const TEMPERATURE: Unit = Unit(&[("degC", 1.)]);
pub const SHARE: Unit = Unit(&[("%", 1e-2), ("", 1.)]);
pub const COUNT: Unit = Unit(&[("", 1.)]);

impl Unit {
    /// `None` for an unknown unit and for what is no finite number.
    #[must_use]
    pub fn read(self, text: &str) -> Option<f64> {
        let text = text.trim();
        let (number, size) = self
            .0
            .iter()
            .find_map(|&(unit, size)| Some((text.strip_suffix(unit)?.trim_end(), size)))?;
        // `parse` also takes words such as `inf`.
        if !number.ends_with(|c: char| c.is_ascii_digit() || c == '.') {
            return None;
        }
        let value: f64 = number.parse().ok()?;
        Some(value * size).filter(|v| v.is_finite())
    }

    #[must_use]
    pub fn write(self, value: f64) -> String {
        // A zero has no sign.
        format!("{}{}", value + 0., self.name())
    }

    /// The unit that is calculated in.
    #[must_use]
    pub fn name(self) -> &'static str {
        self.0.iter().find(|u| u.1 == 1.).map_or("", |u| u.0)
    }

    #[must_use]
    pub fn describe(self) -> String {
        match self.0 {
            [("", _)] => "a number without a unit".into(),
            units => {
                let names: Vec<_> = units
                    .iter()
                    .map(|u| u.0)
                    .filter(|n| !n.is_empty())
                    .collect();
                format!("a number with the unit {}", names.join(" or "))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_read_in_every_unit_of_its_kind_and_in_no_other() {
        for (unit, text, value) in [
            (LENGTH, "14mm", Some(14. * 1e-3)),
            (LENGTH, "1.5 m", Some(1.5)),
            (LENGTH, "2km", Some(2000.)),
            (LENGTH, "-3cm", Some(-3. * 1e-2)),
            (LENGTH, "14", None),
            (LENGTH, "14kg", None),
            (LENGTH, "infm", None),
            (LENGTH, "nanm", None),
            (LENGTH, "1e999m", None),
            (TIME, "2h", Some(7200.)),
            (TIME, "5min", Some(300.)),
            (TIME, "20ms", Some(20. * 1e-3)),
            (TURN_RATE, "90deg/s", Some(PI / 2.)),
            (SHARE, "20%", Some(20. * 1e-2)),
            (SHARE, "0.2", Some(0.2)),
            (TEMPERATURE, "120degC", Some(120.)),
            (COUNT, "3", Some(3.)),
            (COUNT, "3m", None),
        ] {
            assert_eq!(unit.read(text), value, "{text}");
        }
        for (unit, value) in [
            (LENGTH, 0.014),
            (SPEED, 1. / 3.6),
            (SHARE, 0.2),
            (TIME, 7200.),
        ] {
            let text = unit.write(value);
            assert_eq!(unit.read(&text), Some(value), "{text}");
        }
        assert_eq!(LENGTH.write(-0.), "0m");
        assert_eq!(ANGLE.describe(), "a number with the unit deg or rad");
        assert_eq!(COUNT.describe(), "a number without a unit");
    }
}
