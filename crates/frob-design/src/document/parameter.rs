//! The same descriptors drive admission, editing, template help and compilation.
//! Decimal coefficients are integer multiples of 10^-18 SI. Excess precision
//! is refused. Binary floating point enters only at the scene boundary.
use super::{DesignError, Family, Result};
use frob_core::canon::ExactDecimal;
use std::collections::BTreeMap;

const ONE: i128 = 1_000_000_000_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Quantity(&'static str),
    Choice(&'static [&'static str]),
    Count(&'static [u8]),
    Component,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parameter {
    pub name: &'static str,
    pub kind: Kind,
    pub range: Option<(&'static str, &'static str)>,
    pub default: &'static str,
}

const fn q(
    name: &'static str,
    unit: &'static str,
    low: &'static str,
    high: &'static str,
    default: &'static str,
) -> Parameter {
    Parameter {
        name,
        kind: Kind::Quantity(unit),
        range: Some((low, high)),
        default,
    }
}
const fn item(name: &'static str, kind: Kind, default: &'static str) -> Parameter {
    Parameter {
        name,
        kind,
        range: None,
        default,
    }
}

const COMMON: &[Parameter] = &[
    q("control_period", "s", "0.0001", "1", "20ms"),
    q("control_delay", "s", "0", "1", "0s"),
    item("motor_card", Kind::Component, "ideal"),
    item("gear", Kind::Component, "ideal"),
    item("battery", Kind::Component, "ideal"),
    item("sensors", Kind::Component, "ideal"),
];
const MOUNT: &[Parameter] = &[
    q("rated_payload", "kg", "0", "100", "0kg"),
    q("payload_x", "m", "-1", "1", "0m"),
    q("payload_y", "m", "-1", "1", "0m"),
];
const WHEELS: &[Parameter] = &[
    q("wheel_radius", "m", "0.01", "0.5", "60mm"),
    q("wheel_width", "m", "0.005", "0.2", "30mm"),
    q("wheel_mass", "kg", "0.01", "10", "0.2kg"),
    q("axle_torque", "Nm", "0.01", "100", "1.2Nm"),
    q("track", "m", "0.08", "1.5", "240mm"),
    q("body_mass", "kg", "0.1", "200", "5kg"),
];
const ROLE: Kind = Kind::Choice(&["driven", "passive", "caster"]);
const CART: &[Parameter] = &[
    item("wheel_count", Kind::Count(&[3, 4, 5, 6]), "4"),
    q("wheelbase", "m", "0.06", "2", "320mm"),
    q("caster_radius", "m", "0.01", "0.3", "40mm"),
    // A wheel with a flat tread scrubs while the cart turns. With a trail much shorter than its radius it takes so much
    // force to swing round that the casters steer the cart and not its drives.
    q("caster_trail", "m", "0.005", "0.15", "40mm"),
    q("swivel_friction", "Nms/rad", "0", "1", "0.002Nms/rad"),
    item("front_left", ROLE, "driven"),
    item("front_right", ROLE, "driven"),
    item("middle_left", ROLE, "passive"),
    item("middle_right", ROLE, "passive"),
    item("rear_left", ROLE, "passive"),
    item("rear_right", ROLE, "passive"),
];
const BALANCER: &[Parameter] = &[q("com_height", "m", "0.05", "1.5", "0.24m")];
const LEGGED: &[Parameter] = &[
    item("legs", Kind::Count(&[4, 6, 8]), "4"),
    q("thigh", "m", "0.05", "0.6", "0.18m"),
    q("shank", "m", "0.05", "0.6", "0.18m"),
    q("hip_spacing", "m", "0.08", "0.8", "0.32m"),
    q("hip_width", "m", "0.08", "0.8", "0.24m"),
    q("standing_height", "m", "0.08", "1.2", "0.34m"),
    q("foot_radius", "m", "0.01", "0.08", "0.03m"),
    q("body_mass", "kg", "0.5", "200", "6kg"),
    q("hip_mass", "kg", "0.01", "4", "0.1kg"),
    q("thigh_mass", "kg", "0.01", "6", "0.32kg"),
    q("shank_mass", "kg", "0.01", "6", "0.22kg"),
    q("foot_mass", "kg", "0.01", "2", "0.04kg"),
];

impl Family {
    pub fn parameters(self) -> impl Iterator<Item = &'static Parameter> {
        let (wheels, specific) = match self {
            Self::Cart => (WHEELS, CART),
            Self::Balancer => (WHEELS, BALANCER),
            Self::Legged => (&[][..], LEGGED),
        };
        COMMON.iter().chain(MOUNT).chain(wheels).chain(specific)
    }
}

pub(super) fn controls() -> impl Iterator<Item = &'static Parameter> {
    COMMON.iter()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Atom {
    Quantity(i128, &'static str),
    Count(u8),
    Symbol(String),
}

pub(super) type Values = BTreeMap<String, Atom>;

impl Atom {
    pub(super) fn text(&self) -> String {
        match self {
            Self::Count(n) => n.to_string(),
            Self::Symbol(s) => s.clone(),
            Self::Quantity(value, unit) => {
                let n = value.unsigned_abs();
                let mut out = format!(
                    "{}{}.{:018}",
                    if *value < 0 { "-" } else { "" },
                    n / ONE as u128,
                    n % ONE as u128
                );
                out.truncate(out.trim_end_matches('0').trim_end_matches('.').len());
                format!("{out} {unit}")
            }
        }
    }
    pub(super) fn scalar(&self) -> f64 {
        match self {
            Self::Quantity(v, _) => *v as f64 / ONE as f64,
            Self::Count(n) => f64::from(*n),
            Self::Symbol(_) => {
                unreachable!("only checked physical fields are read by the compiler")
            }
        }
    }
}

// Match an entire suffix and carry its scale in powers of ten, without
// passing through the legacy .fbot parser's floating point magnitudes.
fn coefficient(s: &str, shift: i32) -> Option<i128> {
    let value = ExactDecimal::parse(s).ok()?;
    let magnitude = value.as_str().trim_start_matches('-');
    let (whole, fraction) = magnitude.split_once('.').unwrap_or((magnitude, ""));
    let exponent = 18 + shift - i32::try_from(fraction.len()).ok()?;
    let n = format!("{whole}{fraction}").parse::<i128>().ok()?;
    let scaled = n.checked_mul(10_i128.checked_pow(u32::try_from(exponent).ok()?)?)?;
    if value.as_str().starts_with('-') {
        scaled.checked_neg()
    } else {
        Some(scaled)
    }
}

fn quantity(input: &str, target: &str) -> Option<i128> {
    let number = input
        .trim_end_matches(|c: char| c.is_alphabetic() || c == '/' || c == '*')
        .trim_end();
    let token = input[number.len()..].trim();
    let shift = match (target, token) {
        ("m", "mm") | ("s", "ms") | ("kg", "g") => -3,
        ("m", "cm") => -2,
        ("m", "um" | "µm") | ("s", "us" | "µs") => -6,
        ("m", "nm") | ("s", "ns") => -9,
        ("Nm", "N*m") => 0,
        (a, b) if a == b => 0,
        _ => return None,
    };
    coefficient(number, shift)
}

pub(super) fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 96
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

impl Parameter {
    pub(super) fn admit(self, raw: &str) -> Result<Atom> {
        let value = raw.trim();
        let bad = |needed: String| DesignError::range(self.name, raw, needed);
        if !value.is_ascii() && !value.contains('µ') || value.len() > 512 {
            return Err(bad("a short parameter value".into()));
        }
        match self.kind {
            Kind::Quantity(unit) => {
                let input = if self.name == "wheel_radius"
                    && frob_core::planted!(crate::planted::CATALOG, "nc-2875")
                {
                    // Defect: assume millimetres regardless of the supplied unit.
                    format!("{}mm", value.trim_end_matches(|c: char| c.is_alphabetic()))
                } else {
                    value.to_owned()
                };
                let n = quantity(&input,unit).ok_or_else(|| DesignError::new("FROB-REF-102",self.name,raw,
                    format!("an exact decimal with a unit convertible to {unit}, at most 18 fractional SI digits")))?;
                let (lo, hi) = self
                    .range
                    .ok_or_else(|| bad("a parameter with a declared range".into()))?;
                let bounds = coefficient(lo, 0).zip(coefficient(hi, 0));
                if !bounds.is_some_and(|(a, b)| (a..=b).contains(&n)) {
                    return Err(bad(format!("{lo}..={hi} {unit}")));
                }
                Ok(Atom::Quantity(n, unit))
            }
            Kind::Choice(choices) if choices.contains(&value) => Ok(Atom::Symbol(value.into())),
            Kind::Choice(choices) => Err(bad(choices.join(" | "))),
            Kind::Count(choices) => value
                .parse::<u8>()
                .ok()
                .filter(|n| choices.contains(n))
                .map(Atom::Count)
                .ok_or_else(|| bad(format!("one of {choices:?}"))),
            Kind::Component => {
                let (list, needed) = match self.name {
                    "sensors" => (true, "a comma-separated list of sensor names"),
                    "motor_card" => (
                        true,
                        "a card name, ideal, or a list such as hip:qdd-m,knee:qdd-l",
                    ),
                    _ => (false, "a component name or ideal"),
                };
                if !value.split(',').all(identifier) || (!list && value.contains(',')) {
                    return Err(bad(needed.into()));
                }
                Ok(Atom::Symbol(value.into()))
            }
        }
    }
}
