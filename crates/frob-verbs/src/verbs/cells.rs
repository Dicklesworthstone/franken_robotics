//! Evaluation cells on the referee (RC2-11). Files and options become addresses here, addresses become robots on their
//! floors again, and whatever the ledger does not hold yet is run.

// Refusals cross the handler ABI by value, matching sim.run.
#![allow(clippy::result_large_err)]

#[path = "cells/compare.rs"]
pub(super) mod compare;
#[path = "cells/input.rs"]
mod input;
#[path = "cells/mission.rs"]
mod mission;
#[path = "cells/motors.rs"]
mod motors;
#[path = "cells/run.rs"]
mod run;
#[path = "cells/stored.rs"]
pub(super) mod stored;
#[path = "cells/study.rs"]
pub(super) mod study;
#[path = "cells/tested.rs"]
mod tested;
#[cfg(test)]
#[path = "cells/tests.rs"]
mod tests;

pub(super) use input::{Asked, Lab};
pub(super) use run::prepare;

pub(super) fn register(table: &mut HandlerTable) {
    table.register("run.show", Arc::new(FnHandler(stored::show)));
}

use super::{
    control::auto::Control,
    eval_compare,
    sim_run::{
        referee::bad_input,
        scene::{self, into_body},
        stack_guard::unmapped,
    },
};
use crate::{
    dispatch::{HandlerTable, in_process::FnHandler},
    envelope::{HandlerFault, RefusalFields, Tree},
};
use frob_arena::cells::{Cell, NONE, Record, Status};
use frob_chronicle::replay::Clock;
use frob_core::{
    addr::WorldAddr,
    id::{Blake3, BlobHasher},
};
use frob_fsim::referee::{
    Rational, RefereeRefusal,
    batch::{BatchControl, BatchInput, BatchRow, BatchStatus, Draw, Randomization, run_alone},
    profile::{ContactProfiles, ProfileRow},
    scene::{RefereeScene, SceneOptions, SceneStep},
    sill::SillOutcome,
};
use std::{collections::BTreeMap, ops::ControlFlow, sync::Arc, time::Instant};

/// The sill task of `eval compare`: its world, its controller and what it asks for, all of them fixtures of this program.
const SILL: &str = "fixture:sill-crossing";
/// A constant pose, with what `--hold` names.
const HOLD: &str = "fixture:hold:";
const AUTO: &str = "auto:";

/// Refuses a request in a build without the engine.
fn engine() -> Result<(), HandlerFault> {
    let engine = frob_fsim::require(&[frob_fsim::Group::Referee]);
    engine.map_err(|r| HandlerFault::Refused {
        code: "FROB-REF-790".into(),
        fields: RefusalFields::of(&r),
    })
}

/// One registry row for the digest that a cell names. A profile that this program does not know cannot be solved with.
fn profile(digest: &Blake3) -> Result<&'static ProfileRow, HandlerFault> {
    let hex = digest.to_hex();
    let mut rows = ContactProfiles::builtin().profiles.iter();
    rows.find(|row| row.profile.digest() == hex).ok_or_else(|| {
        let required = "a row of registries/contact_profiles.toml in this program";
        bad_input("contact_profile", &hex, required)
    })
}

/// The address as the random draws take it.
fn recorded(at: &frob_core::fork::WorldAddr) -> Result<WorldAddr, HandlerFault> {
    let small = |field: &str, n: u64| {
        u32::try_from(n).map_err(|_| bad_input(field, &n.to_string(), "at most 4294967295"))
    };
    let (world, episode) = (small("world", at.world)?, small("episode", at.episode)?);
    Ok(WorldAddr::recorded(at.run_seed, world, episode))
}

/// How the energy of one source ran: what it gave in all, and the most that it ever gave beyond what it had taken.
#[derive(Default)]
struct Source {
    sum: f64,
    least: f64,
    created: f64,
}

impl Source {
    fn add(&mut self, work: f64) {
        self.sum += work;
        self.least = self.least.min(self.sum);
        self.created = self.created.max(self.sum - self.least);
    }
}

/// What is measured while a cell runs.
struct Seen {
    base: String,
    up: [f64; 3],
    /// Place, and up as the body saw it, at the start.
    start: ([f64; 3], [f64; 3]),
    clock: Clock,
    contacts: Source,
    actuators: Source,
    springs: Source,
    deepest_m: f64,
    most_contact_n: f64,
    most_effort: f64,
    worst_tilt_rad: f64,
    gone_m: f64,
    /// Of one line for each tick that the clock keeps. The lines themselves would grow with the length of the run.
    trace: BlobHasher,
    fault: Option<RefereeRefusal>,
}

impl Seen {
    fn new(scene: &mut RefereeScene, cell: &Cell) -> Result<Self, HandlerFault> {
        let no_link = || bad_input("design", &cell.design, "a robot with a moving link");
        let base = scene
            .facts()
            .link_names
            .first()
            .ok_or_else(no_link)?
            .clone();
        let gravity = scene.facts().gravity_m_s2;
        let g = gravity.iter().map(|x| x * x).sum::<f64>().sqrt();
        let up = if g > 0. {
            gravity.map(|x| -x / g)
        } else {
            [0., 0., 1.]
        };
        let at = scene
            .link_motion(&base)
            .map_err(|r| scene::fault("design", &r))?;
        let mut trace = BlobHasher::new();
        trace.update(format!("0:{}\n", scene.state_digest()).as_bytes());
        let (num, den) = cell.step;
        let whole = |n: u64| i64::try_from(n).ok();
        let clock = whole(num)
            .zip(whole(den))
            .zip(whole(cell.ticks))
            .and_then(|(step, ticks)| Clock::new(step, ticks))
            .ok_or_else(|| bad_input("seconds", &cell.ticks.to_string(), "fewer steps"))?;
        Ok(Self {
            start: (at.position_m, into_body(at.quat_wxyz, up)),
            trace,
            base,
            up,
            clock,
            contacts: Source::default(),
            actuators: Source::default(),
            springs: Source::default(),
            deepest_m: 0.,
            most_contact_n: 0.,
            most_effort: 0.,
            worst_tilt_rad: 0.,
            gone_m: 0.,
            fault: None,
        })
    }

    fn see(&mut self, tick: u64, scene: &mut RefereeScene, step: &SceneStep, last: bool) {
        self.contacts.add(step.work.contacts);
        self.actuators.add(step.work.actuators);
        self.springs.add(step.work.springs);
        self.most_effort = self.most_effort.max(scene.most_effort());
        if step.contacts > 0 {
            for contact in scene.contacts() {
                self.deepest_m = self.deepest_m.max(-contact.distance_m);
                self.most_contact_n = self.most_contact_n.max(contact.normal_force_n);
            }
        }
        if last || i64::try_from(tick).is_ok_and(|t| self.clock.keep(t)) {
            let line = format!("{tick}:{}\n", scene.state_digest());
            self.trace.update(line.as_bytes());
            match scene.link_motion(&self.base) {
                Ok(now) => {
                    let (from, up) = self.start;
                    let way = [0, 1, 2].map(|i| now.position_m[i] - from[i]);
                    let rise = dot(way, self.up);
                    self.gone_m = (dot(way, way) - rise * rise).max(0.).sqrt();
                    let lean = dot(up, into_body(now.quat_wxyz, self.up)).clamp(-1., 1.);
                    self.worst_tilt_rad = self.worst_tilt_rad.max(lean.acos());
                }
                Err(e) => self.fault = Some(e),
            }
        }
    }

    fn measures(&self, seconds: f64) -> BTreeMap<String, f64> {
        let all = [
            ("actuator_work_j", self.actuators.sum),
            ("actuator_created_j", self.actuators.created),
            ("contact_work_j", self.contacts.sum),
            ("contact_created_j", self.contacts.created),
            ("spring_work_j", self.springs.sum),
            ("spring_created_j", self.springs.created),
            ("deepest_penetration_m", self.deepest_m),
            ("most_contact_force_n", self.most_contact_n),
            ("most_effort_n_or_nm", self.most_effort),
            ("gone_m", self.gone_m),
            ("worst_tilt_rad", self.worst_tilt_rad),
            ("seconds", seconds),
        ];
        let finite = all.into_iter().filter(|(_, value)| value.is_finite());
        finite
            .map(|(name, value)| (name.to_owned(), value))
            .collect()
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// The record of a run, or none if it was stopped before its end. `outcome` judges a run that nothing went wrong with.
fn record(
    row: BatchRow,
    seen: Seen,
    step_s: f64,
    outcome: impl FnOnce(&mut BTreeMap<String, f64>) -> (Status, Option<(u64, String)>),
) -> Result<Option<Record>, HandlerFault> {
    if let Some(e) = seen.fault {
        return Err(scene::fault("design", &e));
    }
    let mut measures = seen.measures(row.steps as f64 * step_s);
    let account = row.energy.as_ref();
    measures.extend(account.into_iter().flat_map(scene::motors::measures));
    let (status, failure) = match row.status {
        BatchStatus::Cancelled if frob_core::planted!(crate::planted::CATALOG, "nc-2903") => {
            outcome(&mut measures)
        }
        BatchStatus::Cancelled => return Ok(None),
        BatchStatus::Completed => outcome(&mut measures),
        BatchStatus::Quarantined { tick, error } => {
            (Status::Quarantined, Some((tick, error.reason)))
        }
        BatchStatus::Refused { tick, error } => (Status::Refused, Some((tick, error.reason))),
    };
    Ok(Some(Record {
        status,
        failure,
        ticks: row.steps,
        measures,
        margins: Vec::new(),
        start_digest: row.initial_digest,
        final_digest: row.terminal_digest,
        trace_digest: Some(seen.trace.finalize().to_hex()),
    }))
}

/// Gets every step of a cell that went well, counted from 1, after the measurements. Breaking off ends the run.
type Watch<'a> = dyn FnMut(u64, &mut RefereeScene) -> ControlFlow<()> + 'a;

impl Lab {
    /// Runs one cell from its address alone. `None` means that `stop` came before its end.
    pub(super) fn execute(
        &self,
        cell: &Cell,
        stop: &(dyn Fn() -> bool + Sync),
        watch: &mut Watch<'_>,
    ) -> Result<Option<Record>, HandlerFault> {
        let clock = Instant::now();
        let done = if cell.mission == SILL {
            self.cross(cell, stop, watch)
        } else if mission::is(&cell.mission) {
            self.serve(cell, stop, watch)
        } else {
            self.drive(cell, stop, watch)
        }?;
        if let Some(record) = &done {
            self.took(cell, record.ticks, clock.elapsed().as_secs_f64());
        }
        Ok(done)
    }

    /// A robot on its floor, with the controller that its address names.
    pub(super) fn set_down(&self, cell: &Cell) -> Result<BatchInput<Control>, HandlerFault> {
        let robot = self.robot_of(cell)?;
        let floor = self.floor_of(cell)?;
        let options = options(cell)?;
        let address = recorded(&cell.address)?;
        let of = |ranges: Randomization| ranges.draw(address).map_err(|r| scene::fault("task", &r));
        let (draw, shift, turn) = edits(cell, self.ranges_of(cell)?.map(of).transpose()?)?;
        let baseline = self.baseline_of(cell)?;
        let mut prepared = match baseline {
            Some(_) => robot.standing(floor, &options, draw)?,
            None => {
                robot.prepare_draw(floor, cell.controller.strip_prefix(HOLD), &options, draw)?
            }
        };
        moved(&mut prepared.scene, shift, turn)?;
        let warm = self.warm_of(cell)?.map_err(unmapped)?;
        robot.power(&mut prepared.scene, warm.start)?;
        let (scene, steps) = (&mut prepared.scene, cell.ticks as f64);
        let control = Control::new(scene, prepared.control, baseline.as_ref(), steps);
        Ok(BatchInput {
            design_id: cell.design.clone(),
            address,
            control: control.map_err(|r| scene::fault("design", &r))?,
            scene: prepared.scene,
        })
    }

    fn drive(
        &self,
        cell: &Cell,
        stop: &(dyn Fn() -> bool + Sync),
        watch: &mut Watch<'_>,
    ) -> Result<Option<Record>, HandlerFault> {
        let mut input = self.set_down(cell)?;
        let whole = (cell, cell.ticks);
        let (row, seen, step_s) = go(whole, &mut input, stop, |tick, scene| watch(tick, scene))?;
        let drive = input.control.drive();
        record(row, seen, step_s, |measures| {
            let fell = course(measures, drive).filter(|(_, fell)| *fell);
            // Nobody asked the robot to stay up, so a fall is told and not judged.
            let failure = fell.map(|(at, _)| ((at / step_s).round() as u64, "fell".to_owned()));
            (Status::Completed, failure)
        })
    }

    /// The sill task: the cart crosses, tips over, or is still in front of the sill when its time is up.
    fn cross(
        &self,
        cell: &Cell,
        stop: &(dyn Fn() -> bool + Sync),
        watch: &mut Watch<'_>,
    ) -> Result<Option<Record>, HandlerFault> {
        if let Some(edit) = cell.edits.first() {
            let required = "a cell of the sill task as it is drawn, without edits";
            return Err(bad_input("cells", &edit.field, required));
        }
        let cart = self.cart_of(cell)?;
        let from = cell
            .world
            .strip_prefix(SILL)
            .and_then(|w| w.strip_prefix('/'));
        let from = from.filter(|start| eval_compare::STARTS.contains(start));
        let from =
            from.ok_or_else(|| bad_input("cells", &cell.world, "a world of the sill task"))?;
        let (world, _) = eval_compare::world_at(cell.address.run_seed, cell.address.world, from);
        let (scene, control) = match cart.start(&world, &profile(&cell.profile)?.profile) {
            Ok(started) => started,
            Err(e) => return Ok(Some(unbuilt(e.reason))),
        };
        let mut input = BatchInput {
            design_id: cell.design.clone(),
            address: recorded(&cell.address)?,
            scene,
            control,
        };
        let dt = step(cell)?.1;
        let mut decided = Ok(None);
        let whole = (cell, cell.ticks);
        let (row, seen, step_s) = go(whole, &mut input, stop, |tick, scene| {
            watch(tick, scene)?;
            decided = cart.decided(&world, scene, tick as f64 * dt);
            if matches!(decided, Ok(None)) {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            }
        })?;
        let decided = decided.map_err(|e| scene::fault("design", &e))?;
        let ticks = row.steps;
        record(row, seen, step_s, |measures| match decided {
            Some(SillOutcome::Crossed { at_s }) => {
                measures.insert("crossed_after_s".into(), at_s);
                (Status::Completed, None)
            }
            Some(SillOutcome::Tipped { .. }) => {
                (Status::FailedTask, Some((ticks, "tipped".into())))
            }
            Some(SillOutcome::Stuck) | None => (Status::FailedTask, Some((ticks, "stuck".into()))),
        })
    }
}

/// The engine cannot build this world. That is a result of the cell, as in every other world.
fn unbuilt(reason: String) -> Record {
    Record {
        status: Status::Refused,
        failure: Some((1, reason)),
        ticks: 0,
        measures: BTreeMap::new(),
        margins: Vec::new(),
        start_digest: NONE.into(),
        final_digest: NONE.into(),
        trace_digest: None,
    }
}

/// Measures how well a robot with a controller kept to its course. Returns how long it was on its way until the end or a
/// fall, and whether it fell.
fn course(
    measures: &mut BTreeMap<String, f64>,
    drive: Option<(Tree, bool)>,
) -> Option<(f64, bool)> {
    let (trial, fell) = drive?;
    let number = |name: &str| trial.get(name).and_then(Tree::as_f64);
    for (name, of) in [
        ("course_mean_error_m", "mean_error_m"),
        ("course_most_error_m", "most_error_m"),
    ] {
        measures.extend(number(of).map(|value| (name.to_owned(), value)));
    }
    Some((number("seconds").unwrap_or_default(), fell))
}

/// What an address changes at the start: the draw with its friction, a shift, and a turn, both in world axes.
type Changed = (Option<Draw>, [f64; 3], [f64; 3]);

fn edits(cell: &Cell, mut draw: Option<Draw>) -> Result<Changed, HandlerFault> {
    let (mut shift, mut turn) = ([0.; 3], [0.; 3]);
    for edit in &cell.edits {
        match (edit.at_tick, edit.field.as_str()) {
            (0, "friction_times") => {
                let nominal = || {
                    Randomization::NOMINAL
                        .draw(recorded(&cell.address)?)
                        .map_err(|r| scene::fault("cells", &r))
                };
                let changed = draw.map_or_else(nominal, Ok)?.times_friction(edit.value);
                draw = Some(changed.map_err(|r| scene::fault("cells", &r))?);
            }
            (0, "start_x_m") => shift[0] = edit.value,
            (0, "start_y_m") => shift[1] = edit.value,
            (0, "start_yaw_rad") => turn[2] = edit.value,
            (at, field) => {
                let observed = format!("{field} at step {at}");
                let required = "friction_times, start_x_m, start_y_m or start_yaw_rad at step 0; changes in the middle \
                                of a run come with RC2-18";
                return Err(bad_input("cells", &observed, required));
            }
        }
    }
    Ok((draw, shift, turn))
}

/// Shifts and turns a robot before it starts. Its joints and all speeds stay.
fn moved(scene: &mut RefereeScene, shift: [f64; 3], turn: [f64; 3]) -> Result<(), HandlerFault> {
    if (shift, turn) == ([0.; 3], [0.; 3]) {
        return Ok(());
    }
    let state = scene.state();
    let still = ([0.; 3], [0.; 3], &[][..]);
    let moved = scene.start_near(&state, &[], (shift, turn, &[]), still);
    moved.map_err(|r| scene::fault("design", &r))
}

/// The step of a cell, and its length in seconds.
fn step(cell: &Cell) -> Result<(Rational, f64), HandlerFault> {
    let h = Rational::new(cell.step.0, cell.step.1).ok_or_else(|| unmapped("a step of zero"))?;
    Ok((
        h,
        h.to_f64()
            .ok_or_else(|| unmapped("a step without a length"))?,
    ))
}

/// The contact profile of a cell, solved at the cell's own step, which may be shorter than the profile's.
fn options(cell: &Cell) -> Result<SceneOptions, HandlerFault> {
    let mut contact = profile(&cell.profile)?.profile.clone();
    contact.step = step(cell)?.0;
    Ok(SceneOptions {
        profile: contact,
        ..SceneOptions::default()
    })
}

/// Steps the scene through the cell, `ticks` of its steps at most. `see` may end the run after a step.
fn go<C: BatchControl>(
    (cell, ticks): (&Cell, u64),
    input: &mut BatchInput<C>,
    stop: &(dyn Fn() -> bool + Sync),
    mut see: impl FnMut(u64, &mut RefereeScene) -> ControlFlow<()>,
) -> Result<(BatchRow, Seen, f64), HandlerFault> {
    let (h, step_s) = step(cell)?;
    let mut seen = Seen::new(&mut input.scene, cell)?;
    let row = run_alone(input, h, ticks, stop, |tick, scene, step| {
        let flow = see(tick, scene);
        seen.see(tick, scene, step, flow.is_break());
        if seen.fault.is_some() {
            return ControlFlow::Break(());
        }
        flow
    });
    Ok((row, seen, step_s))
}
