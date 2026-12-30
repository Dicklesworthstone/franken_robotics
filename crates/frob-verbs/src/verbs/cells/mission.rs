//! Cells of a mission (RC2-22): the world and the robot as the mission draws them, the robot sent on its way, and a judge
//! that looks at every step.

use super::{
    HOLD, Lab, Seen, Watch, bad_input, course, dot, edits, go, motors, moved, options, record,
    recorded, scene,
    scene::{Floor, into_body, motors::Powered},
    step, unbuilt, unmapped,
};
use crate::{
    envelope::HandlerFault,
    handlers::{
        control::auto::{Control, Errand},
        scene::Terrain,
    },
};
use frob_arena::cells::{Cell, Margin, Record, Status};
use frob_core::addr::WorldAddr;
use frob_fsim::{
    motor::{EnergyAccount, MotorSet, MotorStart, ZERO_CELSIUS_K},
    referee::{
        Rational, RefereeRefusal,
        batch::{BatchControl, BatchInput, BatchRow, BatchStatus, Draw, Randomization},
        scene::{RefereeScene, SceneStep, errand::EffortLimits},
        sill,
    },
};
use frob_scene::terrain::{Family, World};
use frob_spec::{
    eval::{Sample, ThreeValued},
    judge::{Basis, End, Judge, Judged, Row},
    signal::{Reading, SIGNALS},
    task::{
        TaskError, TaskSpec,
        world::{Drawn, Place, ROBOT, Start},
    },
    way::{self, Way},
};
use std::{mem, ops::ControlFlow, sync::Arc, time::Instant};

/// Stands for the world in the address of a cell, because the mission says how each one is drawn.
pub(super) const WORLD: &str = "mission";
/// The floor of a generated world goes on for 5 m behind its start, and the robot itself needs some of that.
const BEHIND_M: f64 = 4.;
/// The controller is sent on beyond the goal, so that a robot which only comes near its target still reaches the goal.
const BEYOND_M: f64 = 0.1;
/// Directions closer than this are one.
const SAME_WAY_RAD: f64 = 1e-9;
const AHEAD: [f64; 3] = [1., 0., 0.];
const UP: [f64; 3] = [0., 0., 1.];

/// Whether a cell names a mission, and not ranges to draw a robot from.
pub(super) fn is(mission: &str) -> bool {
    mission.starts_with("t:")
}

pub(super) fn refuse(e: &TaskError) -> HandlerFault {
    let observed = format!("{}: {}", e.field, e.observed);
    bad_input("mission", &observed, &e.required)
}

/// A mission as cells name it.
pub(in crate::handlers) struct Mission {
    pub(super) id: String,
    /// Without its name and its study, which change no run.
    pub(super) spec: TaskSpec,
    pub(super) document: Vec<u8>,
    /// Of the ground as it is stated. The controller is made for this friction and for the stated payload, once.
    pub(super) friction: f64,
    pub(super) payload_kg: f64,
    /// Laws of `registries/contact_profiles.toml` that a run on its ground depends on. The contact profile must pass them.
    pub(super) laws: Vec<&'static str>,
}

fn laws(ground: Family) -> &'static [&'static str] {
    match ground {
        // A wheel or a foot meets an upright face.
        Family::Lip | Family::Stairs | Family::Rubble | Family::Gaps => &sill::LAWS,
        Family::Slope => &["slope.slide", "slope.hold", "slope.creep"],
        Family::Patches => &["friction.stop-0"],
        Family::Flat | Family::Rough | Family::Course => &[],
    }
}

impl Mission {
    /// # Errors
    /// Names what a run needs and the mission does not state, or states and no run has yet.
    pub(super) fn new(spec: &TaskSpec) -> Result<Self, HandlerFault> {
        let spec = spec.bare();
        let ground = spec.world.check_run(spec.horizon_s());
        let mut needs = Vec::new();
        for law in spec.world.grounds().flat_map(laws) {
            if !needs.contains(law) {
                needs.push(*law);
            }
        }
        Ok(Self {
            laws: needs,
            id: spec.task_id().map_err(unmapped)?.to_string(),
            document: spec.canonical_bytes().map_err(unmapped)?,
            friction: ground.map_err(|e| refuse(&e))?.friction(),
            payload_kg: spec.world.si("payload").unwrap_or(0.),
            spec,
        })
    }

    /// The steps of a run up to its horizon.
    pub(super) fn steps(&self, step: (u64, u64)) -> Result<u64, HandlerFault> {
        let judge = Judge::new(&self.spec, step).map_err(|e| refuse(&e))?;
        Ok(judge.horizon())
    }

    /// The payloads that a run may have: the stated one and both ends of its range.
    pub(super) fn payloads(&self) -> Vec<f64> {
        let range = self.spec.world.ranges.get("payload");
        let ends = range.into_iter().flat_map(|r| [r.low.si, r.high.si]);
        [self.payload_kg].into_iter().chain(ends).collect()
    }

    /// The values that differ from world to world, by name.
    pub(super) fn drawn(&self, run_seed: u64, world: u32) -> Vec<(String, String)> {
        let drawn = self.spec.world.draw(run_seed, world);
        let names = self.spec.world.ranges.keys();
        // The robot draws this one itself, for every joint.
        let names = names.filter(|name| *name != "velocity_delta");
        names
            .filter_map(|name| Some((name.clone(), drawn.value(name)?.text.clone())))
            .collect()
    }

    /// What the draw of a world changes in the robot.
    fn robot(&self, world: &Drawn, address: WorldAddr) -> Result<Option<Draw>, HandlerFault> {
        let ranges = &self.spec.world.ranges;
        if !ROBOT.iter().any(|(name, _)| ranges.contains_key(*name)) {
            return Ok(None);
        }
        let times = |name: &str| [world.si(name).unwrap_or(1.); 2];
        let velocity = ranges.get("velocity_delta");
        let draw = Randomization {
            friction_scale: times("friction_scale"),
            mass_scale: times("mass_scale"),
            velocity_delta: velocity.map_or([0.; 2], |r| [r.low.si, r.high.si]),
        };
        draw.draw(address)
            .map(Some)
            .map_err(|r| scene::fault("mission", &r))
    }
}

/// The run of a cell that a robot is set out for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trip {
    /// The cell itself.
    Own,
    /// The mission in the world as it is stated, without any draw and without the edits of the cell.
    Stated,
    /// The same without going anywhere.
    Rest,
}

/// A robot where its mission starts.
struct Out {
    input: BatchInput<Sent>,
    eye: Eye,
    judge: Judge,
    powered: Option<Powered>,
    /// What the motors had done when the robot was at the goal of its job.
    there: Option<EnergyAccount>,
}

/// The steps of a cell that take a second.
pub(super) fn second(cell: &Cell) -> Result<u64, HandlerFault> {
    Ok((1. / step(cell)?.1).round() as u64)
}

/// What the motors of a run did, or why there is no such run.
type Motored = Result<(EnergyAccount, MotorSet), String>;

/// Why a cell did not start.
enum Unfit {
    /// This robot cannot stand in this world. That is the result of the cell, and other worlds may do.
    World(String),
    Fault(Box<HandlerFault>),
}

impl From<HandlerFault> for Unfit {
    fn from(fault: HandlerFault) -> Self {
        match fault {
            HandlerFault::Refused { fields, .. } if fields.pointer == "/scene" => {
                Self::World(if fields.observed.is_empty() {
                    fields.message
                } else {
                    format!("{}, needs {}", fields.observed, fields.required)
                })
            }
            fault => Self::Fault(Box::new(fault)),
        }
    }
}

fn unfit(r: RefereeRefusal) -> Unfit {
    scene::fault("design", &r).into()
}

/// The control of a robot on a mission, and the push that it gets.
pub(super) struct Sent {
    control: Control,
    /// After this many steps, and in the axes of the world.
    push: Option<(u64, [f64; 3])>,
    steps: u64,
}

impl BatchControl for Sent {
    fn step(&mut self, scene: &mut RefereeScene, h: Rational) -> Result<SceneStep, RefereeRefusal> {
        if let Some((_, impulse)) = self.push.take_if(|(at, _)| *at == self.steps) {
            scene.push(impulse)?;
        }
        self.steps += 1;
        self.control.step(scene, h)
    }

    fn end(&mut self, scene: &mut RefereeScene) -> Result<(), RefereeRefusal> {
        self.control.end(scene)
    }
}

/// Reads the signals of a mission off a scene.
struct Eye {
    base: String,
    /// In the axes of the first link: its upright, the direction that was the world's way ahead at the start, and the point
    /// whose way counts, which is the one that the controller guides.
    up: [f64; 3],
    ahead: [f64; 3],
    point: [f64; 3],
    /// Where the first link and that point were at the start.
    from: [f64; 3],
    start: [f64; 2],
    way: Option<Way>,
    loads: Option<EffortLimits>,
    /// Whether every driven joint has a motor. Of some of them alone nobody can tell which winding is the hottest, or what
    /// the battery would have given.
    motors: bool,
    step_s: f64,
    /// The speeds and the place on the way at the step before.
    last: Option<([f64; 3], [f64; 3], Option<way::Place>)>,
    /// The temperature and the charge at the step before.
    left: [Option<f64>; 2],
}

fn size(v: [f64; 3]) -> f64 {
    dot(v, v).sqrt()
}

fn less(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| a[i] - b[i])
}

fn flat([x, y, _]: [f64; 3]) -> f64 {
    x.hypot(y)
}

impl Eye {
    fn read(&mut self, scene: &mut RefereeScene, tick: u64) -> Result<Reading, RefereeRefusal> {
        Ok(self.named(scene, tick)?.map(|(_, sample)| sample))
    }

    /// The signals in the order of [`SIGNALS`], after `tick` steps. The second number of a sample bounds how far the value
    /// can have been from this one since the step before.
    fn named(
        &mut self,
        scene: &mut RefereeScene,
        tick: u64,
    ) -> Result<[(&'static str, Option<Sample>); SIGNALS.len()], RefereeRefusal> {
        let now = scene.link_motion(&self.base)?;
        let h = if tick == 0 { 0. } else { self.step_s };
        let [w, x, y, z] = now.quat_wxyz;
        let out = |v| into_body([w, -x, -y, -z], v);
        let (v, spin) = (now.linear_m_s, now.angular_rad_s);
        let (last_v, last_spin, last) = self.last.take().unwrap_or((v, spin, None));
        let by = less(now.position_m, self.from);
        let (up, ahead) = (out(self.up), out(self.ahead));
        let turned = h * size(spin);

        let point = out(self.point);
        let at = [0, 1].map(|i| now.position_m[i] + point[i] - self.start[i]);
        let place = self.way.as_mut().map(|way| way.follow(at));
        // A place on the way can jump where the way has a corner.
        let far = h * flat(v) + turned * size(self.point);
        let on_the_way = |of: fn(&way::Place) -> f64| {
            place.as_ref().map(|place| Sample {
                value: of(place),
                change: last.map_or(far, |last| far.max((of(place) - of(&last)).abs())),
            })
        };

        let contacts = if tick == 0 {
            None
        } else {
            let mut seen = (0., 0.);
            for contact in scene.contacts() {
                if contact.normal_force_n > 0. {
                    seen = (contact.slip_speed_m_s.max(seen.0), seen.1 + 1.);
                }
            }
            Some(seen)
        };
        let load = self.loads.as_ref().filter(|_| tick > 0);
        let motors = scene.motor_reading().filter(|_| self.motors);
        let bus = motors.and_then(|motors| motors.battery);
        let left = [
            motors.map(|motors| motors.winding_k - ZERO_CELSIUS_K),
            bus.map(|(_, charge)| charge),
        ];
        let before = mem::replace(&mut self.left, left);
        let [warm, charge] = [0, 1].map(|i| {
            left[i].map(|value| Sample {
                value,
                change: before[i].map_or(0., |before| (value - before).abs()),
            })
        });
        let sampled = |value, change| Some(Sample { value, change });
        let held = |value| Sample { value, change: 0. };
        let read = [
            ("time", sampled(tick as f64 * self.step_s, h)),
            ("body.rise", sampled(by[2], h * v[2].abs())),
            ("body.tilt", sampled(flat(up).atan2(up[2]), turned)),
            (
                "body.turn",
                // A body that looks straight up or down has no heading.
                (flat(ahead) > turned).then(|| Sample {
                    value: ahead[1].atan2(ahead[0]).abs(),
                    change: turned / (flat(ahead) - turned),
                }),
            ),
            ("body.speed", sampled(flat(v), flat(less(v, last_v)))),
            (
                "body.turn_rate",
                sampled(size(spin), size(less(spin, last_spin))),
            ),
            ("body.moved", sampled(flat(by), h * flat(v))),
            ("body.clearance", None),
            (
                "way.gone",
                // A robot that is told to stand has no way. It backs up when it goes against the world's way ahead.
                on_the_way(|place| place.gone).or(sampled(at[0], far)),
            ),
            ("way.error", on_the_way(|place| place.error)),
            ("goal.distance", on_the_way(|place| place.left)),
            ("contact.slip", contacts.map(|seen| held(seen.0))),
            ("contact.count", contacts.map(|seen| held(seen.1))),
            (
                "joint.load",
                load.map(|limits| held(scene.effort_share(limits))),
            ),
            ("winding.temperature", warm),
            (
                "bus.voltage",
                bus.filter(|_| tick > 0).map(|(volts, _)| held(volts)),
            ),
            ("battery.charge", charge),
        ];
        self.last = Some((v, spin, place));
        Ok(read)
    }
}

/// How far the robot reaches back and forward, along the world's x axis.
fn ends(scene: &mut RefereeScene) -> Result<[f64; 2], Unfit> {
    let back = scene.reach_m([-1., 0., 0.]).map_err(unfit)?;
    let front = scene.reach_m(AHEAD).map_err(unfit)?;
    match (back, front) {
        (Some(back), Some(front)) => Ok([-back, front]),
        _ => Err(Unfit::World("a robot without shapes stands nowhere".into())),
    }
}

/// Moves a robot that stands where the world starts to the place that the mission names. `looks` is its heading now.
fn put(
    scene: &mut RefereeScene,
    base: &str,
    start: &Start,
    (world, origin): (&World, [f64; 3]),
    (looks, balances): (f64, bool),
) -> Result<(), Unfit> {
    let turn = start.heading_rad - looks;
    if turn.abs() > SAME_WAY_RAD {
        moved(scene, [0.; 3], [0., 0., turn])?;
    }
    let approach = world.approach_m();
    match start.place {
        Place::Approach => {
            let front = ends(scene)?[1] - origin[0];
            if front > approach {
                return Err(Unfit::World(format!(
                    "a robot that reaches {front:.3} m ahead at its heading, needs a longer approach than {approach} m"
                )));
            }
        }
        Place::Gap(gap) => {
            let by = scene.drive_up_to(origin[0] + approach, gap);
            let by = by.map_err(unfit)?;
            if by < -BEHIND_M {
                return Err(Unfit::World(format!(
                    "a gap of {gap} m, needs at most {:.3} m, because the floor ends behind the robot",
                    gap + by + BEHIND_M
                )));
            }
        }
        Place::Segment(i) => {
            let way_up = world.way_up(i);
            let [low, high] =
                way_up.ok_or_else(|| unmapped("a start on ground that is no slope"))?;
            let angle = (high[1] - low[1]).atan2(high[0] - low[0]);
            let middle = origin[0] + low[0].midpoint(high[0]);
            // Under the first link, once the middle of the robot is over the middle of the slope.
            let under = |scene: &mut RefereeScene| {
                let [back, front] = ends(scene)?;
                let at = scene.link_motion(base).map_err(unfit)?.position_m;
                let x = at[0] + middle - back.midpoint(front);
                let height = low[1] + (x - origin[0] - low[0]) * angle.tan();
                Ok::<_, Unfit>([x, at[1], origin[2] + height])
            };
            let at = under(scene)?;
            scene.stand_on_rise(at, angle, balances).map_err(unfit)?;
            // It leans now, which moved its middle.
            let at = under(scene)?;
            scene.stand_on_rise(at, angle, true).map_err(unfit)?;
            let [back, front] = ends(scene)?;
            if back < origin[0] + low[0] || front > origin[0] + high[0] {
                return Err(Unfit::World(format!(
                    "a robot of {:.3} m, needs a longer slope than {:.3} m to stand on",
                    front - back,
                    high[0] - low[0]
                )));
            }
        }
    }
    Ok(())
}

/// The corners of a way with its end moved on, so that the goal lies before the end of the course.
fn beyond(way: &Way) -> Vec<[f64; 2]> {
    let mut corners = way.points().to_vec();
    if let [.., from, to] = corners.as_mut_slice() {
        let leg = [to[0] - from[0], to[1] - from[1]];
        let share = BEYOND_M / leg[0].hypot(leg[1]);
        *to = [to[0] + share * leg[0], to[1] + share * leg[1]];
    }
    corners
}

fn truth(of: ThreeValued) -> &'static str {
    match of {
        ThreeValued::Satisfied => "satisfied",
        ThreeValued::Violated => "violated",
        ThreeValued::Unknown => "unknown",
    }
}

fn margin(row: &Row) -> Margin {
    let unit = row.signal.map_or("", |signal| signal.unit.name());
    Margin {
        requirement: row.name.clone(),
        truth: truth(row.truth).to_owned(),
        margin: row.margin.filter(|m| m.is_finite()),
        decided: row.decided.filter(|(_, distance)| distance.is_finite()),
        unit: if unit.is_empty() { "1" } else { unit }.to_owned(),
        basis: match row.basis {
            Basis::Run => "run".to_owned(),
            Basis::Extrapolated => "extrapolated".to_owned(),
            Basis::NotJudged(needs) => format!("not judged: needs {needs}"),
        },
    }
}

/// What the judge says as the status of a cell, and the step and the name of what failed first.
fn outcome(judged: &Judged) -> (Status, Option<(u64, String)>) {
    match judged.truth {
        ThreeValued::Satisfied => (Status::Completed, None),
        ThreeValued::Unknown => (Status::Unknown, None),
        ThreeValued::Violated => {
            let failure = if let Some(End::StartRule(rule)) = judged.end {
                (judged.steps, format!("start-rule:{rule}"))
            } else {
                let at = |row: &Row| row.decided.map_or(judged.steps, |decided| decided.0);
                let bad = judged.rows.iter();
                let bad = bad.filter(|row| row.truth == ThreeValued::Violated);
                let first = bad.min_by_key(|row| at(row));
                first.map_or((judged.steps, "mission".to_owned()), |row| {
                    (at(row), row.name.clone())
                })
            };
            (Status::FailedTask, Some(failure))
        }
    }
}

impl Lab {
    /// Runs a cell of a mission until the mission is decided.
    pub(super) fn serve(
        &self,
        cell: &Cell,
        stop: &(dyn Fn() -> bool + Sync),
        watch: &mut Watch<'_>,
    ) -> Result<Option<Record>, HandlerFault> {
        let warm = match self.warm_of(cell) {
            Err(_) if stop() => return Ok(None),
            warm => match warm? {
                Ok(warm) => warm,
                Err(why) => return Ok(Some(unbuilt(why))),
            },
        };
        let mut out = match self.set_out(cell, Trip::Own, &warm.start) {
            Ok(out) => out,
            Err(Unfit::World(why)) => return Ok(Some(unbuilt(why))),
            Err(Unfit::Fault(fault)) => return Err(*fault),
        };
        let (row, seen, step_s) = send(cell, &mut out, stop, watch)?;
        let drive = out.input.control.control.drive();
        let facts = out.input.scene.facts();
        let weight_n = facts.mass_kg * size(facts.gravity_m_s2);
        let account = row.energy.as_ref();
        let accounts = (account, out.there.as_ref());
        let supply = motors::supply(accounts, out.powered.as_ref(), &warm, weight_n);
        let judged = out.judge.supplied(supply).judged();
        let mut done = record(row, seen, step_s, |measures| {
            if let Some((seconds, true)) = course(measures, drive) {
                measures.insert("fell_after_s".into(), seconds);
            }
            outcome(&judged)
        })?;
        if let Some(done) = &mut done {
            done.measures.extend(warm.measures());
            if !matches!(done.status, Status::Quarantined | Status::Refused) {
                done.margins = judged.rows.iter().map(margin).collect();
            }
        }
        Ok(done)
    }

    /// The mission of a cell once, in the world as it is stated: its motors, and what they did until it was decided, or
    /// until the robot was at the goal of its job. The text says why there is no such run, and `None` that `stop` came
    /// first.
    pub(super) fn through(
        &self,
        cell: &Cell,
        start: &MotorStart,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Motored>, HandlerFault> {
        let mut out = match self.set_out(cell, Trip::Stated, start) {
            Ok(out) => out,
            Err(Unfit::World(why)) => return Ok(Some(Err(why))),
            Err(Unfit::Fault(fault)) => return Err(*fault),
        };
        let clock = Instant::now();
        let (row, _, _) = send(cell, &mut out, stop, &mut |_, _| ControlFlow::Continue(()))?;
        self.took(cell, row.steps, clock.elapsed().as_secs_f64());
        let account = out.there.or(row.energy);
        let (account, powered) = account.zip(out.powered).ok_or_else(|| {
            unmapped(format!("a warm-up of {}, which has no motors", cell.design))
        })?;
        Ok(match row.status {
            BatchStatus::Cancelled => None,
            BatchStatus::Completed => Some(Ok((account, powered.set().clone()))),
            BatchStatus::Quarantined { error, .. } | BatchStatus::Refused { error, .. } => {
                Some(Err(error.reason))
            }
        })
    }

    /// The power that the robot of a cell takes to stand where its mission starts, in watts, over the second of two
    /// seconds, and at most that if its account does not add up. `None` if it does not stay up, or if `stop` came first.
    pub(super) fn at_rest(
        &self,
        cell: &Cell,
        start: &MotorStart,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<f64>, HandlerFault> {
        let mut input = match self.set_out(cell, Trip::Rest, start) {
            Ok(out) => out.input,
            Err(Unfit::World(_)) => return Ok(None),
            Err(Unfit::Fault(fault)) => return Err(*fault),
        };
        let clock = Instant::now();
        let second = second(cell)?;
        let mut before = None;
        let (row, _, step_s) = go((cell, 2 * second), &mut input, stop, |tick, scene| {
            if tick == second {
                before = scene.energy_account().map(|account| account.flow);
            }
            ControlFlow::Continue(())
        })?;
        self.took(cell, row.steps, clock.elapsed().as_secs_f64());
        let fell = input.control.control.drive().is_some_and(|(_, fell)| fell);
        let up = matches!(row.status, BatchStatus::Completed) && !fell;
        let watts = row.energy.zip(before).map(|(now, before)| {
            motors::drawn_at_most(&before, &now.flow) / (second as f64 * step_s)
        });
        // What a robot gives back while it settles is no source for the rest of a job.
        Ok(watts.filter(|_| up).map(|w| w.max(0.)))
    }

    /// Draws the world of a cell, sets its robot down there with its motors as they start, and sends it off.
    fn set_out(&self, cell: &Cell, trip: Trip, start: &MotorStart) -> Result<Out, Unfit> {
        let mission = self.mission_of(cell)?;
        let spec = &mission.spec;
        let address = recorded(&cell.address)?;
        let (world, draw, by, turn) = if trip == Trip::Own {
            let world = spec.world.draw(address.run_seed, address.world);
            let (draw, by, turn) = edits(cell, mission.robot(&world, address)?)?;
            (world, draw, by, turn)
        } else {
            (spec.world.nominal(), None, [0.; 3], [0.; 3])
        };
        let terrain = world.ground().and_then(Terrain::new);
        let terrain = Arc::new(terrain.map_err(|e| Unfit::World(e.to_string()))?);
        let (ground, floor) = (&terrain.world, Floor::World(Arc::clone(&terrain)));
        let robot = self.carrying(&cell.design, world.si("payload").unwrap_or(0.))?;
        let options = options(cell)?;
        let baseline = self.baseline_on(cell, &floor, robot.foot_radius_m)?;
        let mut prepared = match baseline {
            Some(_) => robot.standing(Some(&floor), &options, draw)?,
            None => {
                let hold = cell.controller.strip_prefix(HOLD);
                robot.prepare_draw(Some(&floor), hold, &options, draw)?
            }
        };
        let origin = prepared.origin();
        let origin = origin.ok_or_else(|| unmapped("a generated world without a place"))?;
        let scene = &mut prepared.scene;

        let base = scene.facts().link_names.first().cloned();
        let base = base.ok_or_else(|| unmapped("a robot in a world without a link"))?;
        let loaded = scene.link_motion(&base).map_err(unfit)?;
        let up = into_body(loaded.quat_wxyz, UP);
        let (mut looks, mut balances) = (0., false);
        if let Some(baseline) = &baseline {
            baseline.stand(scene).map_err(unfit)?;
            looks = baseline.place(scene).map_err(unfit)?.1;
            balances = baseline.balances();
        }
        let place = &spec.world.start;
        put(scene, &base, place, (ground, origin), (looks, balances))?;
        moved(scene, by, turn)?;
        let powered = robot.power(scene, start.clone())?;
        let account = scene.energy_account();
        let motors = account.is_some_and(|account| account.ideal.is_empty());

        let at = scene.link_motion(&base).map_err(unfit)?;
        let from = at.position_m;
        let point = match &baseline {
            Some(baseline) => baseline.place(scene).map_err(unfit)?.0,
            None => [from[0], from[1]],
        };
        let way = if spec.goes() && trip != Trip::Rest {
            let left = ground.goal_m() - (from[0] - origin[0]);
            let way = Some(left).filter(|m| *m > 0.).and_then(|m| spec.way(m));
            Some(way.ok_or_else(|| {
                Unfit::World(format!(
                    "a start {:.3} m behind the goal, needs one before it",
                    -left
                ))
            })?)
        } else {
            None
        };
        let control = match &baseline {
            Some(baseline) => {
                let errand = Errand {
                    corners: way.as_ref().map(beyond).unwrap_or_default(),
                    speed_m_s: world.si("speed"),
                    acceleration_m_s2: world.si("acceleration"),
                    world: [origin[0], origin[1]],
                };
                baseline.send(scene, &errand)
            }
            None => Control::new(scene, prepared.control, None, cell.ticks as f64),
        };
        let step_s = step(cell)?.1;
        let eye = Eye {
            up,
            ahead: into_body(at.quat_wxyz, AHEAD),
            point: into_body(at.quat_wxyz, [point[0] - from[0], point[1] - from[1], 0.]),
            from,
            start: point,
            way,
            // A robot with a joint whose limit nobody states has no share of it, and the requirement stays open.
            loads: scene.effort_limits().ok().flatten(),
            motors,
            step_s,
            last: None,
            left: [None; 2],
            base,
        };
        let push = spec.world.push.filter(|_| trip != Trip::Rest);
        let push = push.map(|push| {
            let (sin, cos) = push.direction_rad.sin_cos();
            let impulse = [cos, sin, 0.].map(|x| x * push.impulse_n_s);
            ((push.at_s / step_s).round() as u64, impulse)
        });
        let judge = Judge::new(spec, cell.step).map_err(|e| refuse(&e))?;
        let input = BatchInput {
            design_id: cell.design.clone(),
            address,
            control: Sent {
                control: control.map_err(unfit)?,
                push,
                steps: 0,
            },
            scene: prepared.scene,
        };
        Ok(Out {
            input,
            eye,
            judge: judge.for_world(&world),
            powered,
            there: None,
        })
    }
}

/// Runs a robot that was set out until its mission is decided.
fn send(
    cell: &Cell,
    out: &mut Out,
    stop: &(dyn Fn() -> bool + Sync),
    watch: &mut Watch<'_>,
) -> Result<(BatchRow, Seen, f64), HandlerFault> {
    let refuse = |r: RefereeRefusal| scene::fault("design", &r);
    let Out {
        input,
        eye,
        judge,
        there,
        ..
    } = out;
    let first = eye.read(&mut input.scene, 0).map_err(refuse)?;
    let ticks = if judge.see(&first).is_some() {
        0
    } else {
        cell.ticks
    };
    let mut fault = None;
    let ran = go((cell, ticks), input, stop, |tick, scene| {
        watch(tick, scene)?;
        match eye.read(scene, tick) {
            Ok(reading) => {
                let end = judge.see(&reading);
                if judge.arrived() == Some(tick) {
                    *there = scene.energy_account().cloned();
                }
                end.map_or(ControlFlow::Continue(()), |_| ControlFlow::Break(()))
            }
            Err(e) => {
                fault = Some(e);
                ControlFlow::Break(())
            }
        }
    })?;
    fault.map_or(Ok(ran), |e| Err(refuse(e)))
}

#[cfg(test)]
#[path = "mission_tests.rs"]
mod tests;
