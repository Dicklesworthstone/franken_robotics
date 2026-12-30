//! Numbers with a unit, held as whole micrometres, millionths of a degree, millionths or plain counts.

/// A kind of number: the units it may be written in, each with its size in the smallest one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quantity {
    /// The first is the one it is written with. A unit that ends like another one stands before it.
    units: &'static [(&'static str, i64)],
}

pub const LENGTH: Quantity = Quantity {
    units: &[("mm", 1_000), ("cm", 10_000), ("um", 1), ("m", 1_000_000)],
};
pub const ANGLE: Quantity = Quantity {
    units: &[("deg", 1_000_000)],
};
pub const SHARE: Quantity = Quantity {
    units: &[("", 1_000_000)],
};
pub const COUNT: Quantity = Quantity { units: &[("", 1)] };

impl Quantity {
    /// `None` for an unknown unit, for a number below zero, and for one that is finer than the smallest unit.
    pub fn read(self, text: &str) -> Option<i64> {
        let (number, size) = self
            .units
            .iter()
            .find_map(|&(unit, size)| Some((text.strip_suffix(unit)?, size)))?;
        let (whole, part) = number.split_once('.').unwrap_or((number, "0"));
        let digits = |s: &str| (1..=15).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
        if !digits(whole) || !digits(part) {
            return None;
        }
        let digits: i128 = format!("{whole}{part}").parse().ok()?;
        let tens = 10_i128.pow(part.len() as u32);
        let value = digits * i128::from(size);
        (value % tens == 0)
            .then_some(value / tens)
            .and_then(|v| v.try_into().ok())
    }

    pub fn write(self, value: i64) -> String {
        let (unit, size) = self.units[0];
        let (whole, rest) = (value / size, value % size);
        if rest == 0 {
            return format!("{whole}{unit}");
        }
        let places = size.ilog10() as usize;
        let part = format!("{rest:0places$}");
        format!("{whole}.{}{unit}", part.trim_end_matches('0'))
    }

    /// How many of the smallest unit make one SI unit.
    fn in_si(self) -> f64 {
        match self.units {
            [("deg", _)] => 1e6 * 180. / std::f64::consts::PI,
            [("", 1)] => 1.,
            _ => 1e6,
        }
    }

    pub fn to_si(self, value: i64) -> f64 {
        value as f64 / self.in_si()
    }

    pub fn of_si(self, si: f64) -> i64 {
        (si * self.in_si()).round() as i64
    }

    /// For a message: `a length in mm, cm, um or m`.
    pub fn describe(self) -> String {
        match self.units {
            [("", 1)] => "a whole number".into(),
            [("", _)] => "a number without a unit".into(),
            units => {
                let names: Vec<_> = units.iter().map(|u| u.0).collect();
                format!("a number with the unit {}", names.join(", "))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_read_exactly_or_not_at_all() {
        for (text, value) in [
            ("170mm", Some(170_000)),
            ("0.17m", Some(170_000)),
            ("17cm", Some(170_000)),
            ("12.5mm", Some(12_500)),
            ("3um", Some(3)),
            ("0.0001mm", None),
            ("170", None),
            ("-1mm", None),
            ("1e3mm", None),
            (".5m", None),
            ("5.m", None),
            ("mm", None),
            ("1 mm", None),
            ("9999999999999999mm", None),
        ] {
            assert_eq!(LENGTH.read(text), value, "{text}");
        }
        assert_eq!(ANGLE.read("12.25deg"), Some(12_250_000));
        assert_eq!(SHARE.read("0.8"), Some(800_000));
        assert_eq!(COUNT.read("12"), Some(12));
        assert_eq!(COUNT.read("1.5"), None);
        for text in ["170mm", "0.001mm", "12.5mm", "1000mm"] {
            assert_eq!(LENGTH.write(LENGTH.read(text).unwrap()), text);
        }
        assert_eq!(SHARE.write(800_000), "0.8");
        assert_eq!(ANGLE.write(7_125_000), "7.125deg");
        assert_eq!(COUNT.write(7), "7");
        assert_eq!(LENGTH.to_si(170_000), 0.17);
        assert_eq!(ANGLE.to_si(180_000_000), std::f64::consts::PI);
        for (quantity, value) in [
            (LENGTH, 12_345),
            (ANGLE, 7_125_001),
            (SHARE, 1),
            (COUNT, 50),
        ] {
            assert_eq!(quantity.of_si(quantity.to_si(value)), value);
        }
    }
}
