//! The cards that a run reads: a motor with its gear, a gear, and a battery, as JSON (`frob.card/1`, RC2-16).
//!
//! The document is the one that `BD-069` defines: every field has a value with its unit, an uncertainty and an origin,
//! and a field that is missing or unknown is refused. Three things differ, because the engine knows one thermal node and
//! a linear battery. The winding sheds heat through `g_winding_housing` and `g_housing_ambient` in series, so it is never
//! cooler than one in a housing that warms up first. A battery states the voltages `ocv_empty` and `ocv_full` instead of
//! a table, and `capacity` as energy. Friction has the shape of the engine, and `iron_drag` and `iron_eddy` are its two
//! losses in the iron.

use std::f64::consts::FRAC_1_SQRT_2;
use std::fmt;

use frob_core::canon::{ExactDecimal, write_json};
use frob_core::id::{Blake3, hash_blob};
use frob_core::json::{Json, Limits, Member, admit};
use frob_core::motor::{
    AMBIENT_K, Battery, Drivetrain, MotorSet, MotorStart, ZERO_CELSIUS_K, longest_step_s,
};
use frob_core::qty::{Current, Time};

use super::FCARD_SCHEMA;
use crate::convention::{CurrentConvention, normalize_to_power_invariant_iq};

/// The name of a drive, gear or battery without a card.
pub const IDEAL: &str = "ideal";
/// Ending of a card that stands in a file.
pub const EXTENSION: &str = ".fcard";
/// The cards that come with the program. Their values stand for a class of parts and for no single one.
pub const CATALOGUE: [(&str, &str); 6] = [
    (
        "hub-motor",
        include_str!("../../../../assets/cards/actuator/hub-motor.fcard"),
    ),
    (
        "li-ion-24v",
        include_str!("../../../../assets/cards/battery/li-ion-24v.fcard"),
    ),
    (
        "li-ion-48v",
        include_str!("../../../../assets/cards/battery/li-ion-48v.fcard"),
    ),
    (
        "qdd-l",
        include_str!("../../../../assets/cards/actuator/qdd-l.fcard"),
    ),
    (
        "qdd-m",
        include_str!("../../../../assets/cards/actuator/qdd-m.fcard"),
    ),
    (
        "qdd-s",
        include_str!("../../../../assets/cards/actuator/qdd-s.fcard"),
    ),
];

/// A longer card is refused.
pub const MOST_BYTES: usize = 1 << 20;
/// A file can authorise nothing, and says so.
const FLAGS: [&str; 3] = [
    "execution_authorized",
    "hardware_safety_signoff",
    "sim_to_real_certified",
];
const HEADER: [&str; 7] = [
    "schema", "kind", "name", "class", "revision", "licence", "fields",
];
/// Fields of `BD-069` that a card may state and a run does not use yet.
const NOT_USED: [&str; 17] = [
    "c_housing",
    "control_rate",
    "deflection_limit",
    "encoder_bits",
    "encoder_side",
    "flux_linkage",
    "latency",
    "mass",
    "regen_policy",
    "restitution",
    "series_damping",
    "series_stiffness",
    "stiction_eps",
    "stribeck_shape",
    "t_max_magnet",
    "tooth_dissipation_time",
    "unit_cost",
];

/// Why a card, or a name that stands for one, cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardFault {
    /// `qdd-m.kt.unc`, or the parameter of the design that names the card.
    pub field: String,
    pub observed: String,
    pub required: String,
}

impl fmt::Display for CardFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (field, observed, required) = (&self.field, &self.observed, &self.required);
        write!(f, "{field}: {observed}, needs {required}")
    }
}

impl std::error::Error for CardFault {}

type Result<T> = std::result::Result<T, CardFault>;

fn refuse<T>(field: &str, observed: impl ToString, required: impl ToString) -> Result<T> {
    Err(CardFault {
        field: field.into(),
        observed: observed.to_string(),
        required: required.to_string(),
    })
}

/// The spellings of a unit without signs of multiplication and powers, each with its size as a power of ten.
#[derive(Clone, Copy)]
struct Unit(&'static [(&'static str, i32)]);

const NUMBER: Unit = Unit(&[("", 0)]);
const TORQUE_CONSTANT: Unit = Unit(&[("Nm/A", 0)]);
const BACK_EMF: Unit = Unit(&[("Vs/rad", 0)]);
const RESISTANCE: Unit = Unit(&[("ohm", 0), ("mohm", -3)]);
const PER_KELVIN: Unit = Unit(&[("1/K", 0)]);
const INDUCTANCE: Unit = Unit(&[("H", 0), ("mH", -3), ("uH", -6)]);
const INERTIA: Unit = Unit(&[("kgm2", 0), ("gcm2", -7)]);
const TORQUE: Unit = Unit(&[("Nm", 0), ("mNm", -3)]);
const DAMPING: Unit = Unit(&[("Nms/rad", 0)]);
const STIFFNESS: Unit = Unit(&[("Nm/rad", 0)]);
const TURN_RATE: Unit = Unit(&[("rad/s", 0)]);
const ANGLE: Unit = Unit(&[("rad", 0), ("mrad", -3)]);
const HEAT_CAPACITY: Unit = Unit(&[("J/K", 0)]);
const CONDUCTANCE: Unit = Unit(&[("W/K", 0)]);
const TEMPERATURE: Unit = Unit(&[("degC", 0)]);
const CURRENT: Unit = Unit(&[("A", 0), ("mA", -3)]);
const VOLTAGE: Unit = Unit(&[("V", 0)]);
const FREQUENCY: Unit = Unit(&[("Hz", 0), ("kHz", 3)]);
const ENERGY: Unit = Unit(&[("Wh", 0), ("kWh", 3)]);

impl Unit {
    /// `None` for another unit and for what is no plain decimal number.
    fn read(self, text: &str) -> Option<f64> {
        let text = text.trim();
        let end = text.find(|c: char| !matches!(c, '0'..='9' | '.' | '-'));
        let (number, unit) = text.split_at(end.unwrap_or(text.len()));
        let unit: String = unit
            .replace(['·', '*', '^', ' '], "")
            .replace('Ω', "ohm")
            .replace('²', "2");
        let (_, power) = self.0.iter().find(|(name, _)| *name == unit)?;
        let number = ExactDecimal::parse(number).ok()?;
        let value: f64 = format!("{}e{power}", number.as_str()).parse().ok()?;
        value.is_finite().then_some(value)
    }

    fn name(self) -> &'static str {
        self.0[0].0
    }
}

/// Where a value may lie.
#[derive(Clone, Copy)]
enum Range {
    Any,
    Positive,
    NotNegative,
    Share,
    PositiveShare,
    AtLeastOne,
}

impl Range {
    fn holds(self, x: f64) -> bool {
        match self {
            Self::Any => true,
            Self::Positive => x > 0.0,
            Self::NotNegative => x >= 0.0,
            Self::Share => (0.0..=1.0).contains(&x),
            Self::PositiveShare => x > 0.0 && x <= 1.0,
            Self::AtLeastOne => x >= 1.0,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Any => "a number",
            Self::Positive => "a number above 0",
            Self::NotNegative => "a number that is not negative",
            Self::Share => "a number from 0 to 1",
            Self::PositiveShare => "a number above 0 and at most 1",
            Self::AtLeastOne => "a number that is at least 1",
        }
    }
}

/// A value, and how far the truth may lie from it.
struct Amount {
    value: f64,
    within: f64,
}

fn text<'a>(place: &str, value: Option<&'a Json<'_>>) -> Result<&'a str> {
    match value.map(|v| (v, v.as_str().filter(|s| !s.trim().is_empty()))) {
        Some((_, Some(s))) => Ok(s),
        Some(_) => refuse(place, "something else", "a text"),
        None => refuse(place, "missing", "a text"),
    }
}

/// The members of a document, for the messages of one card.
struct Fields<'b, 'a> {
    card: String,
    members: &'b [Member<'a>],
    read: Vec<&'static str>,
}

impl<'b, 'a> Fields<'b, 'a> {
    fn place(&self, name: &str) -> String {
        format!("{}.{name}", self.card)
    }

    /// The object behind a field, with a value, an uncertainty and an origin.
    fn get(&mut self, name: &'static str) -> Result<&'b Json<'a>> {
        self.read.push(name);
        match self.members.iter().find(|m| m.name == name) {
            Some(m) => Ok(&m.value.value),
            None => refuse(
                &self.place(name),
                "missing",
                "a value: what a card leaves out is never filled in",
            ),
        }
    }

    fn amount(&mut self, name: &'static str, unit: Unit, range: Range) -> Result<Amount> {
        let field = self.get(name)?;
        let place = self.place(name);
        let written = text(&place, field.get("value").map(|v| &v.value))?;
        let Some(value) = unit.read(written) else {
            let required = match unit.name() {
                "" => "a decimal number without a unit".to_owned(),
                unit => format!("a decimal number with the unit {unit}"),
            };
            return refuse(&place, written, required);
        };
        if !range.holds(value) {
            return refuse(&place, written, range.name());
        }
        let within = uncertainty(&place, field, Some((unit, value)))?;
        Ok(Amount { value, within })
    }

    fn number(&mut self, name: &'static str, unit: Unit, range: Range) -> Result<f64> {
        Ok(self.amount(name, unit, range)?.value)
    }

    fn kelvin(&mut self, name: &'static str) -> Result<f64> {
        Ok(self.number(name, TEMPERATURE, Range::Any)? + ZERO_CELSIUS_K)
    }

    fn choice(&mut self, name: &'static str, of: &[&'static str]) -> Result<&'static str> {
        let field = self.get(name)?;
        let place = self.place(name);
        let written = text(&place, field.get("value").map(|v| &v.value))?;
        match of.iter().find(|c| **c == written) {
            Some(c) => Ok(*c),
            None => refuse(&place, written, of.join(" or ")),
        }
    }

    /// Checks what no part of the reader asked for, and returns the fields that a run does not use.
    fn rest(&self) -> Result<Vec<String>> {
        let mut unused = Vec::new();
        for m in self.members {
            let place = self.place(&m.name);
            for part in m.value.as_object().unwrap_or_default() {
                let condition = part.name == "at" && m.name == "r_phase";
                if !condition && !["value", "unc", "prov"].contains(&part.name.as_str()) {
                    return refuse(
                        &format!("{place}.{}", part.name),
                        "unknown",
                        "value, unc and prov",
                    );
                }
            }
            origin(&place, &m.value.value)?;
            uncertainty(&place, &m.value.value, None)?;
            if self.read.contains(&m.name.as_str()) {
                continue;
            }
            if !NOT_USED.contains(&m.name.as_str()) {
                let known = self.read.join(", ");
                return refuse(
                    &place,
                    "unknown",
                    format!("a field of this kind of card: {known}"),
                );
            }
            unused.push(m.name.clone());
        }
        Ok(unused)
    }
}

/// How far the truth may lie from the value. Without `of` only the form counts.
fn uncertainty(place: &str, field: &Json<'_>, of: Option<(Unit, f64)>) -> Result<f64> {
    let place = format!("{place}.unc");
    let unc = field.get("unc").map(|v| &v.value);
    let kind = text(&place, unc.and_then(|u| u.get("kind")).map(|v| &v.value))?;
    let part = |name: &str| {
        text(
            &format!("{place}.{name}"),
            unc.and_then(|u| u.get(name)).map(|v| &v.value),
        )
    };
    let amount = |name: &str, unit: Unit| -> Result<f64> {
        let written = part(name)?;
        match unit.read(written) {
            Some(x) => Ok(x),
            None => refuse(
                &format!("{place}.{name}"),
                written,
                format!("a decimal number, unit `{}`", unit.name()),
            ),
        }
    };
    let bad =
        |observed: String| -> Result<f64> { refuse(&place, observed, "a range around the value") };
    let within = match (kind, of) {
        ("exact", _) => 0.0,
        ("abs", None) => part("half_width").map(|_| 0.0)?,
        ("abs", Some((unit, _))) => amount("half_width", unit)?,
        ("rel", _) => {
            let share = amount("half_width", NUMBER)?;
            if !(0.0..1.0).contains(&share) {
                return bad(format!("a relative half width of {share}"));
            }
            of.map_or(0.0, |(_, value)| share * value.abs())
        }
        ("normal", None) => part("sigma").map(|_| 0.0)?,
        // The range that holds 95 % of the parts.
        ("normal", Some((unit, _))) => 2.0 * amount("sigma", unit)?,
        ("interval", None) => {
            part("lo")?;
            part("hi").map(|_| 0.0)?
        }
        ("interval", Some((unit, value))) => {
            let (low, high) = (amount("lo", unit)?, amount("hi", unit)?);
            if !(low..=high).contains(&value) {
                return bad(format!("{low} to {high} around {value}"));
            }
            (value - low).max(high - value)
        }
        (other, _) => {
            return refuse(&place, other, "exact, abs, rel, interval or normal");
        }
    };
    if within >= 0.0 {
        Ok(within)
    } else {
        bad(within.to_string())
    }
}

/// Checks that a field says where its value comes from.
fn origin(place: &str, field: &Json<'_>) -> Result<()> {
    let place = format!("{place}.prov");
    let prov = field.get("prov").map(|v| &v.value);
    let class = text(&place, prov.and_then(|p| p.get("class")).map(|v| &v.value))?;
    let needs = |parent: Option<&Json<'_>>, names: &[&str]| -> Result<()> {
        for name in names {
            text(
                &format!("{place}.{name}"),
                parent.and_then(|p| p.get(name)).map(|v| &v.value),
            )?;
        }
        Ok(())
    };
    match class {
        "generic" => Ok(()),
        "assumed" => needs(prov, &["note"]),
        "measured" => needs(prov, &["dataset", "cell"]),
        "datasheet" => {
            let cite = prov.and_then(|p| p.get("cite")).map(|v| &v.value);
            needs(cite, &["title", "rev", "locator", "source"])
        }
        other => refuse(&place, other, "datasheet, measured, generic or assumed"),
    }
}

/// A gear between a motor and its joint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gear {
    ratio: f64,
    forward: f64,
    back: f64,
    half_backlash: f64,
    stiffness: f64,
    damping: f64,
}

impl Gear {
    fn read(f: &mut Fields<'_, '_>) -> Result<Self> {
        Ok(Self {
            ratio: f.number("gear_ratio", NUMBER, Range::AtLeastOne)?,
            forward: f.number("efficiency_forward", NUMBER, Range::PositiveShare)?,
            back: f.number("efficiency_back", NUMBER, Range::Share)?,
            half_backlash: f.number("backlash", ANGLE, Range::NotNegative)? / 2.0,
            stiffness: f.number("tooth_stiffness", STIFFNESS, Range::Positive)?,
            damping: f.number("tooth_damping", DAMPING, Range::NotNegative)?,
        })
    }

    /// The motor with this gear in the place of its own.
    #[must_use]
    pub fn on(&self, motor: Drivetrain) -> Drivetrain {
        Drivetrain {
            ratio: self.ratio,
            stiffness_nm_rad: self.stiffness,
            damping_nm_s: self.damping,
            half_backlash_rad: self.half_backlash,
            efficiency_forward: self.forward,
            efficiency_back: self.back,
            ..motor
        }
    }
}

/// What a card describes.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// A motor with its gear, and the highest voltage that its driver takes.
    Motor(Box<Drivetrain>, Volts),
    Gear(Gear),
    Battery(Battery),
}

/// A voltage of a card.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Volts(f64);

/// The motor of a card as the direct-current motor that draws the same power from the bus.
///
/// Heat `R i²`, torque `k i` and back-EMF `k w` hold for the power-invariant current of the q axis. An inverter with
/// sine-wave modulation gives that axis at most the voltage of the bus over √2. With √2 times the constant, twice the
/// resistance and inductance, and the current over √2, heat, torque and power stay the same and the whole voltage of the
/// bus is the limit. These are the values between two of the three terminals.
fn motor(f: &mut Fields<'_, '_>) -> Result<Part> {
    let convention = f.choice(
        "current_convention",
        &["dc", "q-axis", "phase-peak", "phase-rms"],
    )?;
    let modulation = f.choice("modulation", &["dc", "svm-linear"])?;
    let (convention, of_bus) = match (convention, modulation) {
        ("dc", "dc") => (CurrentConvention::Dc, 1.0),
        ("q-axis", "svm-linear") => (CurrentConvention::PowerInvariantQAxis, FRAC_1_SQRT_2),
        ("phase-peak", "svm-linear") => (CurrentConvention::PhasePeak, FRAC_1_SQRT_2),
        ("phase-rms", "svm-linear") => (CurrentConvention::PhaseRms, FRAC_1_SQRT_2),
        _ => {
            return refuse(
                &f.place("modulation"),
                format!("{modulation} with currents as {convention}"),
                "dc for dc, and svm-linear for the currents of a three-phase motor",
            );
        }
    };
    let axis = normalize_to_power_invariant_iq(Current::new(1.0), convention).value();
    let current = axis * of_bus;

    let kt = f.amount("kt", TORQUE_CONSTANT, Range::Positive)?;
    let ke = f.amount("ke", BACK_EMF, Range::Positive)?;
    let (of_torque, of_speed) = (kt.value / axis, ke.value * axis);
    // The conversion is rounded in fewer than eight steps, which must not refuse a card that is exact.
    let rounded = f64::from(8_u8) * f64::EPSILON * of_torque;
    if (of_torque - of_speed).abs() > kt.within / axis + ke.within * axis + rounded {
        return refuse(
            &f.place("ke"),
            format!(
                "{} V s/rad beside {} N m/A, which makes or loses power",
                ke.value, kt.value
            ),
            format!(
                "about {} V s/rad for the convention that the card states",
                of_torque / axis
            ),
        );
    }
    let constant = of_torque / of_bus;

    let resistance = f.number("r_phase", RESISTANCE, Range::Positive)? / (of_bus * of_bus);
    let place = f.place("r_phase.at.t_ref");
    let at = f
        .get("r_phase")?
        .get("at")
        .and_then(|a| a.get("t_ref"))
        .map(|v| &v.value);
    let at = text(&place, at)?;
    let Some(at) = TEMPERATURE.read(at) else {
        return refuse(&place, at, "a decimal number with the unit degC");
    };
    let inductance = |x: f64| x / (of_bus * of_bus);
    let peak = f.number("i_peak", CURRENT, Range::Positive)? * current;
    let continuous = f.number("i_continuous", CURRENT, Range::Positive)? * current;
    let gear = Gear::read(f)?;
    // Friction at the output side acts on the rotor through the gear of the card.
    let turns = match f.choice("side", &["motor", "output"])? {
        "output" => gear.ratio,
        _ => 1.0,
    };
    let to_housing = f.number("g_winding_housing", CONDUCTANCE, Range::Positive)?;
    let to_ambient = f.number("g_housing_ambient", CONDUCTANCE, Range::Positive)?;
    let supply = f.number("v_nominal", VOLTAGE, Range::Positive)?;
    let most = f.number("v_max", VOLTAGE, Range::Positive)?;

    let motor = gear.on(Drivetrain {
        rotor_inertia_kg_m2: f.number("j_rotor", INERTIA, Range::Positive)?,
        torque_constant_nm_a: constant,
        back_emf_v_s: constant,
        resistance_ohm: resistance,
        resistance_at_k: at + ZERO_CELSIUS_K,
        copper_per_k: f.number("alpha_r", PER_KELVIN, Range::NotNegative)?,
        magnet_per_k: f.number("alpha_flux", PER_KELVIN, Range::NotNegative)?,
        inductance_q_h: inductance(f.number("l_q", INDUCTANCE, Range::Positive)?),
        inductance_d_h: inductance(f.number("l_d", INDUCTANCE, Range::Positive)?),
        pole_pairs: f.number("pole_pairs", NUMBER, Range::AtLeastOne)?,
        peak_current_a: peak,
        continuous_current_a: continuous,
        current_loop_hz: f.number("current_loop", FREQUENCY, Range::Positive)?,
        iron_nm: f.number("iron_drag", TORQUE, Range::NotNegative)?,
        eddy_nm_s: f.number("iron_eddy", DAMPING, Range::NotNegative)?,
        coulomb_nm: f.number("coulomb", TORQUE, Range::NotNegative)? / turns,
        breakaway_nm: f.number("breakaway", TORQUE, Range::NotNegative)? / turns,
        stribeck_rad_s: f.number("stribeck_velocity", TURN_RATE, Range::Positive)? * turns,
        viscous_nm_s: f.number("viscous", DAMPING, Range::NotNegative)? / (turns * turns),
        ratio: 1.0,
        stiffness_nm_rad: 1.0,
        damping_nm_s: 0.0,
        half_backlash_rad: 0.0,
        efficiency_forward: 1.0,
        efficiency_back: 1.0,
        thermal_k_w: 1.0 / to_housing + 1.0 / to_ambient,
        heat_capacity_j_k: f.number("c_winding", HEAT_CAPACITY, Range::Positive)?,
        derate_k: f.kelvin("t_derate")?,
        hottest_k: f.kelvin("t_max_winding")?,
        gear_heat_share: f.number("gear_heat_share", NUMBER, Range::Share)?,
        supply_v: supply,
    });
    reachable(f, &motor, most)?;
    Ok(Part::Motor(Box::new(motor), Volts(most)))
}

/// The ratings of a card have to be possible for the motor that it describes.
fn reachable(f: &Fields<'_, '_>, m: &Drivetrain, most_v: f64) -> Result<()> {
    let whole = m.pole_pairs.fract() == 0.0;
    if !whole {
        return refuse(&f.place("pole_pairs"), m.pole_pairs, "a whole number");
    }
    if m.supply_v > most_v {
        return refuse(&f.place("v_max"), most_v, "at least v_nominal");
    }
    if m.breakaway_nm < m.coulomb_nm {
        return refuse(
            &f.place("breakaway"),
            "less than coulomb",
            "at least coulomb",
        );
    }
    if m.derate_k >= m.hottest_k || m.derate_k <= AMBIENT_K {
        return refuse(
            &f.place("t_derate"),
            format!("{} degC", m.derate_k - ZERO_CELSIUS_K),
            "a temperature above 25 degC and below t_max_winding",
        );
    }
    if m.continuous_current_a > m.peak_current_a {
        return refuse(
            &f.place("i_continuous"),
            "more than i_peak",
            "at most i_peak",
        );
    }
    let stall = m.resistance_ohm * m.peak_current_a;
    if stall > m.supply_v {
        return refuse(
            &f.place("i_peak"),
            format!("{stall} V for the resistance alone"),
            format!("a current that v_nominal, {} V, can drive", m.supply_v),
        );
    }
    let square = m.continuous_current_a * m.continuous_current_a;
    let warm = m.warmed(AMBIENT_K, square, None);
    if warm > m.hottest_k {
        return refuse(
            &f.place("i_continuous"),
            format!("{} degC in the long run", warm - ZERO_CELSIUS_K),
            "a current that keeps the winding below t_max_winding",
        );
    }
    Ok(())
}

fn battery(f: &mut Fields<'_, '_>) -> Result<Part> {
    let mut volts = |name| f.number(name, VOLTAGE, Range::Positive);
    let (cutoff_v, empty_v) = (volts("v_cutoff")?, volts("ocv_empty")?);
    let (full_v, clamp_v) = (volts("ocv_full")?, volts("v_clamp")?);
    if !(cutoff_v <= empty_v && empty_v < full_v && full_v <= clamp_v) {
        return refuse(
            &f.place("ocv_full"),
            format!("{cutoff_v}, {empty_v}, {full_v} and {clamp_v} V"),
            "v_cutoff, ocv_empty, ocv_full and v_clamp in growing order",
        );
    }
    Ok(Part::Battery(Battery {
        empty_v,
        full_v,
        resistance_ohm: f.number("r0", RESISTANCE, Range::Positive)?,
        capacity_wh: f.number("capacity", ENERGY, Range::Positive)?,
        cutoff_v,
        clamp_v,
        discharge_a: f.number("i_discharge", CURRENT, Range::Positive)?,
        charge_a: f.number("i_charge", CURRENT, Range::NotNegative)?,
    }))
}

/// A card with every field checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub name: String,
    /// The file beside the design, by the name that the design gives it. `None` for one of the catalogue.
    pub file: Option<String>,
    pub part: Part,
    /// Fields that a run does not use yet.
    pub unused: Vec<String>,
    /// The canonical bytes, whose digest is the identity of the card.
    pub bytes: Vec<u8>,
}

impl Card {
    /// Reads and checks a card. `source` stands in the messages until the card has told its name.
    ///
    /// # Errors
    /// Names the first field that is missing, unknown, has another unit, or cannot be true beside the others.
    pub fn read(source: &str, bytes: &[u8]) -> Result<Self> {
        let limits = Limits {
            max_bytes: MOST_BYTES,
            ..Limits::default()
        };
        let doc = match admit(bytes, &limits) {
            Ok(doc) => doc,
            Err(e) => return refuse(source, e, "a JSON document"),
        };
        let place = |name: &str| format!("{source}.{name}");
        let Some(members) = doc.value().as_object() else {
            return refuse(source, "something else", "an object");
        };
        for m in members {
            let name = m.name.as_str();
            if FLAGS.contains(&name) {
                if m.value.value != Json::Bool(false) {
                    return refuse(
                        &place(name),
                        "something else",
                        "false: a file authorises nothing",
                    );
                }
            } else if !HEADER.contains(&name) {
                return refuse(&place(name), "unknown", HEADER.join(", "));
            }
        }
        for flag in FLAGS {
            if doc.value().get(flag).is_none() {
                return refuse(&place(flag), "missing", "false");
            }
        }
        let member = |name: &str| text(&place(name), doc.value().get(name).map(|v| &v.value));
        let schema = member("schema")?;
        if schema != FCARD_SCHEMA {
            return refuse(&place("schema"), schema, FCARD_SCHEMA);
        }
        let (name, kind) = (member("name")?.to_owned(), member("kind")?);
        member("class")?;
        member("licence")?;
        let revision = doc.value().get("revision").and_then(|v| v.as_int53().ok());
        if revision.is_none_or(|n| n < 1) {
            return refuse(
                &place("revision"),
                "missing or below 1",
                "a whole number from 1",
            );
        }
        let Some(members) = doc.value().get("fields").and_then(|v| v.value.as_object()) else {
            return refuse(&place("fields"), "missing", "the fields of the card");
        };
        let mut fields = Fields {
            card: name.clone(),
            members,
            read: Vec::new(),
        };
        let part = match kind {
            "actuator" => motor(&mut fields)?,
            "transmission" => Part::Gear(Gear::read(&mut fields)?),
            "battery" => battery(&mut fields)?,
            other => {
                return refuse(&place("kind"), other, "actuator, transmission or battery");
            }
        };
        let unused = fields.rest()?;
        let bytes = match write_json(doc.value()) {
            Ok(bytes) => bytes.as_bytes().to_vec(),
            Err(e) => {
                return refuse(
                    source,
                    e.to_string(),
                    "a document with one way to be written",
                );
            }
        };
        Ok(Self {
            name,
            file: None,
            part,
            unused,
            bytes,
        })
    }

    #[must_use]
    pub fn digest(&self) -> Blake3 {
        hash_blob(&self.bytes)
    }
}

/// The three parameters of a design that name cards.
#[derive(Debug, Clone, Copy)]
pub struct Names<'a> {
    pub motor: &'a str,
    pub gear: &'a str,
    pub battery: &'a str,
}

/// The cards that a design names, read and checked, before anybody asks which joints they are for.
#[derive(Debug, Clone, PartialEq)]
pub struct Cards {
    /// Each card once, in the order of the names.
    cards: Vec<Card>,
    /// The entries of `motor_card`: a joint or its last part, `None` for all of them, and the card, `None` for an ideal
    /// drive.
    motors: Vec<(Option<String>, Option<usize>)>,
    gear: Option<usize>,
    battery: Option<usize>,
}

/// The motors of a robot, joint by joint.
#[derive(Debug, Clone, PartialEq)]
pub struct Bound {
    pub set: MotorSet,
    /// Joint, motor card, and the card of the gear if it is not the one of the motor.
    pub joints: Vec<(String, String, Option<String>)>,
}

impl Cards {
    /// Reads the cards that a design names. `motor` is one card for all driven joints, or a list `hip:qdd-m,knee:qdd-l`
    /// with the names of joints or the last parts of them; the joints that it leaves out keep ideal drives. Every motor
    /// keeps the gear of its card if `gear` is `ideal`. `open` reads a file. `None` means that no joint has a motor.
    ///
    /// # Errors
    /// Names the parameter of the design, or the field of the card.
    pub fn read(
        names: Names<'_>,
        open: &mut dyn FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Option<Self>> {
        let mut cards: Vec<Card> = Vec::new();
        let mut card = |field: &str, name: &str| -> Result<Option<usize>> {
            if name == IDEAL {
                return Ok(None);
            }
            let read = load(field, name, open)?;
            if let Some(i) = cards.iter().position(|c| *c == read) {
                return Ok(Some(i));
            }
            cards.push(read);
            Ok(Some(cards.len() - 1))
        };
        let mut motors = Vec::new();
        for entry in names.motor.split(',') {
            let (which, name) = match entry.split_once(':') {
                Some((which, name)) => (Some(which.to_owned()), name),
                None if entry == names.motor => (None, entry),
                None => return refuse("motor_card", entry, "a list of entries joint:card"),
            };
            motors.push((which, card("motor_card", name)?));
        }
        if motors.iter().all(|(_, with)| with.is_none()) {
            for (field, name) in [("gear", names.gear), ("battery", names.battery)] {
                if name != IDEAL {
                    let required = "ideal, or a card in motor_card: an ideal drive has no gear and draws no current";
                    return refuse(field, name, required);
                }
            }
            return Ok(None);
        }
        let read = Self {
            gear: card("gear", names.gear)?,
            battery: card("battery", names.battery)?,
            motors,
            cards,
        };
        read.gear()?;
        let pack = read.pack()?;
        for (_, i) in &read.motors {
            let Some(i) = *i else { continue };
            let Part::Motor(_, most) = &read.cards[i].part else {
                return read.other("motor_card", i, "motor");
            };
            if let Some(pack) = pack.filter(|p| Volts(p.clamp_v) > *most) {
                return refuse(
                    "battery",
                    format!("a bus of up to {} V", pack.clamp_v),
                    format!("at most {} V, the v_max of {}", most.0, read.cards[i].name),
                );
            }
        }
        Ok(Some(read))
    }

    fn other<T>(&self, field: &str, i: usize, kind: &str) -> Result<T> {
        let required = format!("the card of a {kind}");
        refuse(field, &self.cards[i].name, required)
    }

    fn gear(&self) -> Result<Option<Gear>> {
        match self.gear.map(|i| (i, &self.cards[i].part)) {
            None => Ok(None),
            Some((_, Part::Gear(gear))) => Ok(Some(*gear)),
            Some((i, _)) => self.other("gear", i, "gear"),
        }
    }

    fn pack(&self) -> Result<Option<Battery>> {
        match self.battery.map(|i| (i, &self.cards[i].part)) {
            None => Ok(None),
            Some((_, Part::Battery(pack))) => Ok(Some(*pack)),
            Some((i, _)) => self.other("battery", i, "battery"),
        }
    }

    /// Gives every joint of `driven`, the joints of a robot that have a drive, its motor.
    ///
    /// # Errors
    /// Names an entry that fits no joint, and a joint that two entries fit.
    pub fn on(&self, driven: &[String]) -> Result<Bound> {
        let mut chosen: Vec<Option<Option<usize>>> = vec![None; driven.len()];
        for (which, with) in &self.motors {
            let mut found = false;
            for (joint, choice) in driven.iter().zip(&mut chosen) {
                if which
                    .as_ref()
                    .is_some_and(|which| !ends_with_part(joint, which))
                {
                    continue;
                }
                if choice.is_some() {
                    let observed = format!("two entries for the joint {joint}");
                    return refuse("motor_card", observed, "one entry for each joint");
                }
                (*choice, found) = (Some(*with), true);
            }
            if !found {
                let observed = which.as_deref().unwrap_or("a card");
                return refuse("motor_card", observed, one_of(driven));
            }
        }
        let gear = self.gear()?;
        let of_gear = self.gear.map(|i| self.cards[i].name.clone());
        let mut bound = Bound {
            set: MotorSet {
                joints: Vec::new(),
                battery: self.pack()?,
                start: MotorStart::default(),
            },
            joints: Vec::new(),
        };
        for (joint, i) in driven.iter().zip(&chosen) {
            let Some(i) = i.flatten() else { continue };
            let Part::Motor(motor, _) = &self.cards[i].part else {
                return self.other("motor_card", i, "motor");
            };
            let motor = gear.map_or(**motor, |gear| gear.on(**motor));
            bound.set.joints.push((joint.clone(), motor));
            let named = (joint.clone(), self.cards[i].name.clone(), of_gear.clone());
            bound.joints.push(named);
        }
        Ok(bound)
    }

    /// The longest step that a run of a robot with these motors may have.
    ///
    /// # Errors
    /// Names the parameter of the design whose card is not a gear.
    pub fn longest_step(&self) -> Result<Time> {
        let gear = self.gear()?;
        let with_motors = self.motors.iter().filter_map(|(_, i)| *i);
        let motors: Vec<_> = with_motors
            .filter_map(|i| match &self.cards[i].part {
                Part::Motor(motor, _) => Some(gear.map_or(**motor, |gear| gear.on(**motor))),
                _ => None,
            })
            .collect();
        Ok(Time::new(longest_step_s(&motors)))
    }

    #[must_use]
    pub fn all(&self) -> &[Card] {
        &self.cards
    }

    /// The names of files and what stands in them.
    pub fn files(&self) -> impl Iterator<Item = (&str, &[u8])> {
        let named = self.cards.iter();
        named.filter_map(|c| Some((c.file.as_deref()?, c.bytes.as_slice())))
    }

    /// For each entry of `motor_card` a joint or its last part, `None` for all, and the card, `None` for an ideal drive.
    pub fn motors(&self) -> impl Iterator<Item = (Option<&str>, Option<&Card>)> {
        let entries = self.motors.iter();
        entries.map(|(which, i)| (which.as_deref(), i.map(|i| &self.cards[i])))
    }

    /// The card that replaces the gear of every motor.
    #[must_use]
    pub fn gear_card(&self) -> Option<&Card> {
        self.gear.map(|i| &self.cards[i])
    }

    #[must_use]
    pub fn battery(&self) -> Option<&Card> {
        self.battery.map(|i| &self.cards[i])
    }

    /// The identity of the motors of a design: which joints have them, the digest of every card, and the names of the
    /// files, by which a ledger keeps them.
    #[must_use]
    pub fn digest(&self) -> Blake3 {
        let digest = |i: Option<usize>| {
            i.map_or(IDEAL.into(), |i| {
                let card = &self.cards[i];
                let file = card.file.as_deref().unwrap_or("-");
                format!("{} {file}", card.digest())
            })
        };
        let mut lines = format!(
            "battery {}\ngear {}\n",
            digest(self.battery),
            digest(self.gear)
        );
        for (which, i) in &self.motors {
            let which = which.as_deref().unwrap_or("*");
            lines += &format!("motor {} {which}\n", digest(*i));
        }
        hash_blob(lines.as_bytes())
    }
}

fn load(field: &str, name: &str, open: &mut dyn FnMut(&str) -> Result<Vec<u8>>) -> Result<Card> {
    if name.ends_with(EXTENSION) {
        return Ok(Card {
            file: Some(name.into()),
            ..Card::read(name, &open(name)?)?
        });
    }
    match CATALOGUE.iter().find(|(known, _)| *known == name) {
        Some((_, text)) => Card::read(name, text.as_bytes()),
        None => {
            let known: Vec<_> = CATALOGUE.iter().map(|c| c.0).collect();
            let known = known.join(", ");
            refuse(
                field,
                name,
                format!("ideal, one of {known}, or a {EXTENSION} file beside the design"),
            )
        }
    }
}

/// Whether `part` is the name of the joint or its last part, as `hip` is of `leg0_left_hip`.
fn ends_with_part(joint: &str, part: &str) -> bool {
    joint
        .strip_suffix(part)
        .is_some_and(|start| start.is_empty() || start.ends_with(['_', '-', '.', '/']))
}

fn one_of(driven: &[String]) -> String {
    if driven.is_empty() {
        return "a design with driven joints".into();
    }
    format!(
        "a driven joint or its last part, and a card; the joints are {}",
        driven.join(", ")
    )
}
