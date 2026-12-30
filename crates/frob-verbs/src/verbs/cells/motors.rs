//! Cells whose robot has motors (RC2-16): how its battery and its windings stand in an address, and what has to be measured
//! before such a cell can start.

use super::{Lab, SILL, bad_input, input::each, mission, scene::motors::Powered};
use crate::envelope::HandlerFault;
use frob_arena::cells::{Cell, IDEAL, NONE};
use frob_fsim::motor::{AMBIENT_K, EnergyAccount, Flow, Line, MotorStart, ZERO_CELSIUS_K};
use frob_spec::{
    judge::Supply,
    signal::BATTERY,
    task::world::{HOTTEST_C, Winding, WorldSpec},
};
use std::collections::BTreeMap;

const CHARGE: &str = "charge:";
const SOAKED: &str = "soaked:";
const COLD: &str = "cold";
const STEADY: &str = "steady";
/// The shares are [`frob_fsim::motor::MOST_MISSING`] and [`frob_fsim::motor::MOST_STEPPED`].
const ADDS_UP: &str =
    "an energy account that adds up within 1 % and of which the time step makes at most 2 %";

/// How the motors of a cell start, and what was measured of them before.
#[derive(Debug, Clone, Default)]
pub(super) struct Warm {
    pub start: MotorStart,
    /// Joints whose winding the job would make hotter than it may be.
    pub overheated: Vec<String>,
    /// What the robot takes to stand, in watts.
    pub standing_w: Option<f64>,
    /// The account of the run that says how warm the motors get does not add up.
    pub doubt: bool,
}

/// A start that was measured, or why there is none.
pub(super) type Measured = Result<Warm, String>;

impl Warm {
    /// For the record of a cell, beside what its run measures itself.
    pub fn measures(&self) -> impl Iterator<Item = (String, f64)> {
        let hottest = self.start.winding_k.iter().copied().reduce(f64::max);
        let overheated = self.overheated.iter();
        overheated
            .map(|joint| (format!("motors.overheated/{joint}"), 1.))
            .chain(hottest.map(|k| ("motors.start_k".to_owned(), k)))
            .chain(self.standing_w.map(|w| ("motors.standing_w".to_owned(), w)))
    }
}

/// The start that an address states, and whether its windings are as warm as the job makes them, which is not stated but
/// measured.
fn stated(cell: &Cell) -> Result<(MotorStart, bool), HandlerFault> {
    // Every number has one spelling, so that one start has one address.
    let number = |text: &str, most: f64| {
        let number = text.parse::<f64>().ok();
        number.filter(|x| x.to_string() == text && (0. ..=most).contains(x))
    };
    let wrong = |field: &str, value: &str, required: String| {
        bad_input("cell", &format!("{field} {value}"), &required)
    };
    let charge = match cell.battery.as_str() {
        NONE => Some(1.),
        text => text.strip_prefix(CHARGE).and_then(|x| number(x, 1.)),
    };
    let charge = charge.ok_or_else(|| {
        let required = format!("none, or {CHARGE} and a share from 0 to 1");
        wrong("battery", &cell.battery, required)
    })?;
    let winding_k = match cell.winding.as_str() {
        NONE | COLD | STEADY => Some(Vec::new()),
        text => text
            .strip_prefix(SOAKED)
            .and_then(|x| number(x, HOTTEST_C))
            .map(|c| vec![ZERO_CELSIUS_K + c]),
    };
    let winding_k = winding_k.ok_or_else(|| {
        let required = format!(
            "none, {COLD}, {STEADY}, or {SOAKED} and degrees Celsius from 0 to {HOTTEST_C}"
        );
        wrong("winding", &cell.winding, required)
    })?;
    Ok((MotorStart { charge, winding_k }, cell.winding == STEADY))
}

/// Everything that decides what is measured before a cell starts. Its world is not in it, because the measurement is made
/// in the world as the mission states it.
fn key(cell: &Cell) -> String {
    let (num, den) = cell.step;
    let names = [
        &cell.design,
        &cell.motors,
        &cell.battery,
        &cell.winding,
        &cell.mission,
        &cell.controller,
    ];
    let names = names.map(String::as_str).join(" ");
    format!("{names} {} {num}/{den}", cell.profile)
}

/// Whether the job is a way and a time, so that a robot which is there early has to stand for the rest.
fn rests(cell: &Cell, world: &WorldSpec) -> bool {
    cell.battery != NONE && world.si("distance").is_some() && world.si("duration").is_some()
}

/// What came out of the battery between two moments of a run. Energy that the account misses, or that contacts and the time
/// step made, the motors would have had to give, so it counts as drawn.
pub(super) fn drawn_at_most(before: &Flow, now: &Flow) -> f64 {
    let into = |line| now.get(line) - before.get(line);
    let made = |line| (-into(line)).max(0.);
    let missed = (now.sum() - before.sum()).max(0.);
    made(Line::Contact) + made(Line::Integration) + missed - into(Line::Battery)
}

/// What a run says about the battery of its robot, from its account at the end and at the goal of its job if the robot got
/// there. `weight_n` is the weight of the robot with its payload.
pub(super) fn supply(
    (account, there): (Option<&EnergyAccount>, Option<&EnergyAccount>),
    powered: Option<&Powered>,
    warm: &Warm,
    weight_n: f64,
) -> Supply {
    let pack = powered.and_then(|powered| powered.set().battery);
    let Some(account) = account else {
        return Supply::Unknown(BATTERY);
    };
    if !account.ideal.is_empty() {
        // Whoever gives a robot a battery asks how long it lasts, and what the other joints draw is not known.
        return pack.map_or(Supply::Unknown(BATTERY), |_| Supply::Doubtful(BATTERY));
    }
    let mut accounts = [Some(account), there].into_iter().flatten();
    if warm.doubt || accounts.any(|account| account.doubt().is_some()) {
        return Supply::Doubtful(ADDS_UP);
    }
    pack.map_or(Supply::Unknown(BATTERY), |pack| Supply::Known {
        drawn_j: there.unwrap_or(account).drawn_j(),
        usable_j: pack.capacity_wh * 3600. * warm.start.charge,
        weight_n,
        standing_w: warm.standing_w,
    })
}

impl Lab {
    /// Writes the motors of a robot into an address, and how they start: as the mission of the cell says, and else full
    /// and cold.
    pub(super) fn equip(&self, cell: &mut Cell) -> Result<(), HandlerFault> {
        let Some(cards) = &self.robot_of(cell)?.motors else {
            return Ok(());
        };
        let world = self.missions.get(&cell.mission).map(|m| &m.spec.world);
        let charge = world.map_or(1., |world| world.start.charge);
        let winding = world.map_or(Winding::Cold, WorldSpec::winding);
        cell.motors = format!("motors:{}", cards.digest());
        if cards.battery().is_some() {
            cell.battery = format!("{CHARGE}{charge}");
        }
        cell.winding = match winding {
            Winding::Cold => COLD.to_owned(),
            Winding::Steady => STEADY.to_owned(),
            Winding::Soaked(celsius) => format!("{SOAKED}{celsius}"),
        };
        Ok(())
    }

    /// Refuses an address that gives a robot other motors than its design does, or a start that its mission does not state.
    pub(super) fn check_motors(&self, cell: &Cell) -> Result<(), HandlerFault> {
        let mut own = Cell {
            motors: IDEAL.into(),
            battery: NONE.into(),
            winding: NONE.into(),
            ..cell.clone()
        };
        if cell.mission != SILL {
            self.equip(&mut own)?;
        }
        let (_, steady) = stated(cell)?;
        // Without a mission nobody but the address states the start, and there is no job that could make it steady.
        if !mission::is(&cell.mission) && !steady {
            for (own, stated) in [
                (&mut own.battery, &cell.battery),
                (&mut own.winding, &cell.winding),
            ] {
                if own != NONE && stated != NONE {
                    own.clone_from(stated);
                }
            }
        }
        for (field, stated, own) in [
            ("motors", &cell.motors, &own.motors),
            ("battery", &cell.battery, &own.battery),
            ("winding", &cell.winding, &own.winding),
        ] {
            if stated != own {
                let required = format!("{own}, as its design and its mission have it");
                return Err(bad_input("cell", &format!("{field} {stated}"), &required));
            }
        }
        Ok(())
    }

    /// Measures what these cells need to know about their motors before they start, once for all worlds of a mission. If
    /// `stop` comes first, the cells have no start and do not run.
    pub fn warm_up<'a>(
        &mut self,
        cells: impl IntoIterator<Item = &'a Cell>,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Result<(), HandlerFault> {
        let mut needed: BTreeMap<String, &Cell> = BTreeMap::new();
        for cell in cells {
            if !self.warm.contains_key(&key(cell)) && self.steps_before(cell)? > 0 {
                needed.entry(key(cell)).or_insert(cell);
            }
        }
        let needed: Vec<_> = needed.into_iter().collect();
        let made = each(&needed, |(_, cell)| self.warmed(cell, stop));
        for ((key, _), warm) in needed.into_iter().zip(made) {
            self.warm.extend(warm?.map(|warm| (key, warm)));
        }
        Ok(())
    }

    /// Forgets what [`Self::warm_up`] measured, so that it measures again.
    pub(super) fn cool_down(&mut self) {
        self.warm.clear();
    }

    /// The most steps that [`Self::warm_up`] makes for a cell.
    pub(super) fn steps_before(&self, cell: &Cell) -> Result<u64, HandlerFault> {
        if cell.motors == IDEAL || !mission::is(&cell.mission) {
            return Ok(0);
        }
        let through = if stated(cell)?.1 { cell.ticks } else { 0 };
        let world = &self.mission_of(cell)?.spec.world;
        let rest = if rests(cell, world) {
            2 * mission::second(cell)?
        } else {
            0
        };
        Ok(through + rest)
    }

    /// The same for many cells: each measurement once, with a cell that needs it.
    pub(super) fn before<'a>(
        &self,
        cells: &[&'a Cell],
    ) -> Result<Vec<(&'a Cell, u64)>, HandlerFault> {
        let mut of = BTreeMap::new();
        for cell in cells {
            let steps = self.steps_before(cell)?;
            if steps > 0 {
                of.entry(key(cell)).or_insert((*cell, steps));
            }
        }
        Ok(of.into_values().collect())
    }

    /// How the motors of a cell start.
    pub(super) fn warm_of(&self, cell: &Cell) -> Result<Measured, HandlerFault> {
        if self.steps_before(cell)? == 0 {
            let (start, _) = stated(cell)?;
            return Ok(Ok(Warm {
                start,
                ..Warm::default()
            }));
        }
        let warm = self.warm.get(&key(cell)).cloned();
        warm.ok_or_else(|| Self::missing("start of the motors", &cell.motors))
    }

    /// `None` if `stop` came first.
    fn warmed(
        &self,
        cell: &Cell,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Measured>, HandlerFault> {
        let world = &self.mission_of(cell)?.spec.world;
        let (start, steady) = stated(cell)?;
        let mut warm = Warm {
            start,
            ..Warm::default()
        };
        if steady {
            let (account, motors) = match self.through(cell, &warm.start, stop)? {
                None => return Ok(None),
                Some(Err(why)) => {
                    let why = format!("the cold run that says how warm the motors get: {why}");
                    return Ok(Some(Err(why)));
                }
                Some(Ok(measured)) => measured,
            };
            warm.doubt = account.doubt().is_some();
            for (joint, motor) in &motors.joints {
                let own = account.joints.iter().find(|j| j.joint == *joint);
                let mean = match own {
                    Some(own) if account.seconds > 0. => own.square_a2_s / account.seconds,
                    _ => 0.,
                };
                let kelvin = motor.warmed(AMBIENT_K, mean, world.si("duration"));
                if kelvin >= motor.hottest_k {
                    warm.overheated.push(joint.clone());
                }
                warm.start.winding_k.push(kelvin.min(motor.hottest_k));
            }
        }
        if rests(cell, world) {
            warm.standing_w = self.at_rest(cell, &warm.start, stop)?;
        }
        Ok((!stop()).then_some(Ok(warm)))
    }
}

#[cfg(test)]
#[path = "motors_tests.rs"]
mod tests;
