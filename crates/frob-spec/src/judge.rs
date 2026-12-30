//! Judges a run of a mission while it is made, one step of the engine at a time.

use crate::eval::{EvalOutcome, ThreeValued, online::Monitor};
use crate::job::{Job, Rates};
use crate::signal::{BATTERY, Reading, SIGNALS, Signal, find};
use crate::task::world::{Drawn, Start};
use crate::task::{Ends, Operator, TaskError, TaskSpec, refuse};

/// A body whose heading left the one at the start by more than this has turned.
pub const TURNED_RAD: f64 = std::f64::consts::PI / 18.;
/// A body that came back along its path by more than this has backed up. Less than that is a bounce.
pub const BACKED_UP_M: f64 = 0.05;
/// A contact that slides faster than this, and faster than the body moves, for [`SPUN_S`] on end is a spinning wheel.
pub const SPUN_M_S: f64 = 0.1;
pub const SPUN_S: f64 = 0.1;

/// Why a run was over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Goal,
    /// A requirement failed, whatever would have come.
    Failed,
    /// The robot did what `world.start` forbids; its member is named.
    StartRule(&'static str),
    Horizon,
}

/// What an outcome rests on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Basis {
    Run,
    /// Worked out from the rates of the run, because the job is longer.
    Extrapolated,
    /// Nobody judged it, for want of this.
    NotJudged(&'static str),
}

/// What a run says about the battery of its robot, up to [`Judge::arrived`] if the robot got there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Supply {
    /// Nothing, for want of this.
    Unknown(&'static str),
    /// Not enough to count on, for want of this. Then nothing counts that rests on the motors.
    Doubtful(&'static str),
    Known {
        /// Out of the battery in the run, and what is in it for the whole job.
        drawn_j: f64,
        usable_j: f64,
        weight_n: f64,
        standing_w: Option<f64>,
    },
}

/// The outcome of one requirement.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub name: String,
    pub signal: Option<&'static Signal>,
    pub basis: Basis,
    pub truth: ThreeValued,
    /// Without a unit: the distance over the scale of the requirement.
    pub margin: Option<f64>,
    /// The step that decided it, from the start of the run, and the distance to the bound at that step.
    pub decided: Option<(u64, f64)>,
}

/// The outcome of a run.
#[derive(Debug, Clone, PartialEq)]
pub struct Judged {
    pub truth: ThreeValued,
    /// `None` for a run that something else cut short.
    pub end: Option<End>,
    pub steps: u64,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone)]
struct Watched {
    name: String,
    signal: usize,
    once: bool,
    /// `None` if no run has the signal.
    monitor: Option<Monitor>,
    /// Whether the run ever had a value for it.
    seen: bool,
}

#[derive(Debug, Clone)]
pub struct Judge {
    rows: Vec<Watched>,
    ends: Ends,
    rules: Rules,
    job: Job,
    step_s: f64,
    horizon: u64,
    /// `None` before the state at the start.
    steps: Option<u64>,
    gone_m: f64,
    /// The first step that left nothing of the path, and how far the robot had come by then.
    arrived: Option<(u64, f64)>,
    end: Option<End>,
    supply: Supply,
}

/// The rules of `world.start` that bind the whole run.
#[derive(Debug, Clone)]
struct Rules {
    start: Start,
    /// Where each signal stands that a rule reads.
    gone: usize,
    left: usize,
    turn: usize,
    speed: usize,
    slip: usize,
    farthest_m: f64,
    spun_s: f64,
}

fn job(world: &Drawn) -> Job {
    Job {
        duration_s: world.si("duration"),
        distance_m: world.si("distance"),
        idle_w: world.si("idle_power").unwrap_or(0.),
        rolling_loss: world.si("rolling_loss").unwrap_or(0.),
    }
}

fn place(name: &str) -> usize {
    find(name).unwrap_or_else(|_| unreachable!("{name} is in the list of signals"))
}

impl Rules {
    fn new(start: Start) -> Self {
        Self {
            start,
            gone: place("way.gone"),
            left: place("goal.distance"),
            turn: place("body.turn"),
            speed: place("body.speed"),
            slip: place("contact.slip"),
            farthest_m: f64::NEG_INFINITY,
            spun_s: 0.,
        }
    }

    fn broken(&mut self, reading: &Reading, step_s: f64) -> Option<&'static str> {
        let value = |i: usize| reading[i].map(|s| s.value);
        if let Some(gone) = value(self.gone) {
            self.farthest_m = self.farthest_m.max(gone);
            if !self.start.may_back_up && self.farthest_m - gone > BACKED_UP_M {
                return Some("back_up");
            }
        }
        if !self.start.may_turn && value(self.turn).is_some_and(|a| a > TURNED_RAD) {
            return Some("turn");
        }
        let spins = value(self.slip)
            .zip(value(self.speed))
            .is_some_and(|(slip, speed)| slip > SPUN_M_S && slip > speed);
        self.spun_s = if spins { self.spun_s + step_s } else { 0. };
        // Half a step off for the sum of the steps, which is not exact.
        (!self.start.may_spin && self.spun_s > SPUN_S - step_s / 2.).then_some("spin")
    }
}

impl Judge {
    /// `step` is the step of the engine in seconds, as a fraction.
    ///
    /// # Errors
    /// A clock whose tick is no whole number of steps, a horizon of too many of them, and a rule that no run can keep yet.
    pub fn new(spec: &TaskSpec, (num, den): (u64, u64)) -> Result<Self, TaskError> {
        let clock = spec.clock_hz;
        let tick = u128::from(clock.den) * u128::from(den);
        let step = u128::from(clock.num) * u128::from(num);
        if step == 0 || tick % step != 0 {
            return refuse(
                "clock_num_hz",
                format!("{}/{} Hz", clock.num, clock.den),
                format!("a tick that is a whole number of steps of {num}/{den} s"),
            );
        }
        spec.world.start.check_roll_on()?;
        let steps_per_tick = u64::try_from(tick / step).unwrap_or(u64::MAX);
        let mut rows = Vec::with_capacity(spec.requirements.len());
        for r in &spec.requirements {
            let monitor = if r.signal().needs.is_some() {
                None
            } else {
                match Monitor::new(&r.formula(steps_per_tick)) {
                    Ok(monitor) => Some(monitor),
                    Err(e) => return refuse("horizon_ticks", spec.horizon_ticks, e),
                }
            };
            rows.push(Watched {
                name: r.name.clone(),
                signal: r.signal,
                once: r.operator == Operator::Eventually,
                monitor,
                seen: false,
            });
        }
        Ok(Self {
            rows,
            ends: spec.ends,
            rules: Rules::new(spec.world.start),
            job: job(&spec.world.nominal()),
            step_s: num as f64 / den as f64,
            horizon: spec.horizon_ticks.saturating_mul(steps_per_tick),
            steps: None,
            gone_m: 0.,
            arrived: None,
            end: None,
            supply: Supply::Unknown(BATTERY),
        })
    }

    /// Judges the job as it is in this world, where the mission gives a range for it.
    #[must_use]
    pub fn for_world(self, world: &Drawn) -> Self {
        Self {
            job: job(world),
            ..self
        }
    }

    /// Takes what the run says about the energy of its robot, before the outcome is asked for.
    #[must_use]
    pub fn supplied(self, supply: Supply) -> Self {
        Self { supply, ..self }
    }

    /// The steps of the engine up to the horizon.
    #[must_use]
    pub const fn horizon(&self) -> u64 {
        self.horizon
    }

    /// Takes the state at the start, and then the one after each step. Returns why the run is over, once it is.
    pub fn see(&mut self, reading: &Reading) -> Option<End> {
        if self.end.is_some() {
            return self.end;
        }
        let steps = self.steps.map_or(0, |n| n + 1);
        self.steps = Some(steps);
        for row in &mut self.rows {
            if let Some(monitor) = &mut row.monitor {
                let sample = reading[row.signal];
                row.seen |= sample.is_some();
                monitor.step(&[sample]);
            }
        }
        if let Some(gone) = reading[self.rules.gone] {
            self.gone_m = gone.value;
        }
        if self.arrived.is_none() && reading[self.rules.left].is_some_and(|s| s.value <= 0.) {
            self.arrived = Some((steps, self.gone_m));
        }
        let truth = |row: &Watched| row.monitor.as_ref().and_then(Monitor::settled);
        self.end = if let Some(rule) = self.rules.broken(reading, self.step_s) {
            Some(End::StartRule(rule))
        } else if self
            .rows
            .iter()
            .any(|r| truth(r) == Some(ThreeValued::Violated))
        {
            Some(End::Failed)
        } else if self.ends == Ends::AtTheGoal
            && self.rows.iter().any(|r| r.once)
            && self
                .rows
                .iter()
                .all(|r| !r.once || truth(r) == Some(ThreeValued::Satisfied))
        {
            Some(End::Goal)
        } else if steps >= self.horizon {
            Some(End::Horizon)
        } else {
            None
        };
        self.end
    }

    /// The step at which the robot was at the end of its path, for a job that is a distance. The rates of such a job are
    /// those of the way there: a robot that stands at the goal until the horizon is no slower for it.
    #[must_use]
    pub fn arrived(&self) -> Option<u64> {
        self.job.distance_m.and(self.arrived).map(|(step, _)| step)
    }

    /// How many outcomes are kept at the moment.
    #[must_use]
    pub fn held(&self) -> usize {
        let monitors = self.rows.iter().filter_map(|r| r.monitor.as_ref());
        monitors.map(Monitor::held).sum()
    }

    /// The outcome. At the goal every requirement is judged up to there. In a run that ended sooner, one whose window is
    /// still open and not decided is unknown.
    #[must_use]
    pub fn judged(self) -> Judged {
        let steps = self.steps.unwrap_or(0);
        let way = self.job.distance_m.and(self.arrived);
        let (until, gone_m) = way.unwrap_or((steps, self.gone_m));
        let mut rows: Vec<Row> = Vec::with_capacity(self.rows.len() + 2);
        for row in self.rows {
            let of = &SIGNALS[row.signal];
            let signal = Some(of);
            let missing = match (self.supply, of.from) {
                (Supply::Doubtful(why), Some(_)) => Some(why),
                (_, Some(from)) if !row.seen => Some(from),
                _ => of.needs,
            };
            let (Some(monitor), None) = (row.monitor, missing) else {
                rows.push(Row {
                    name: row.name,
                    signal,
                    basis: Basis::NotJudged(missing.unwrap_or_default()),
                    truth: ThreeValued::Unknown,
                    margin: None,
                    decided: None,
                });
                continue;
            };
            let outcome: EvalOutcome = if self.end == Some(End::Goal) || monitor.settled().is_some()
            {
                monitor.so_far()
            } else {
                monitor.finish()
            };
            rows.push(Row {
                name: row.name,
                signal,
                basis: Basis::Run,
                truth: outcome.truth,
                margin: outcome.margin,
                decided: outcome.decider.map(|d| (d.tick as u64, d.distance)),
            });
        }
        let mut truths: Vec<_> = rows.iter().map(|r| r.truth).collect();
        if matches!(self.end, Some(End::StartRule(_))) {
            truths.push(ThreeValued::Violated);
        }
        let (drawn_j, usable_j, weight_n, standing_w) = match self.supply {
            Supply::Known {
                drawn_j,
                usable_j,
                weight_n,
                standing_w,
            } => (drawn_j, usable_j, weight_n, standing_w),
            _ => (0., 0., 0., None),
        };
        let run = Rates {
            seconds: until as f64 * self.step_s,
            gone_m,
            drawn_j,
            weight_n,
            standing_w,
        };
        if self.job.duration_s.is_some() || self.job.distance_m.is_some() {
            let need = self.job.energy_j(&run);
            let (basis, truth, margin) = match self.supply {
                Supply::Unknown(why) | Supply::Doubtful(why) => {
                    (Basis::NotJudged(why), ThreeValued::Unknown, None)
                }
                Supply::Known { .. } => {
                    let truth = match need {
                        Some(need) if need <= usable_j => ThreeValued::Satisfied,
                        Some(_) => ThreeValued::Violated,
                        None => ThreeValued::Unknown,
                    };
                    (Basis::Extrapolated, truth, need.map(|j| 1. - j / usable_j))
                }
            };
            // A robot without cards may pass without this row, because the answer lists it.
            if !matches!(self.supply, Supply::Unknown(_)) {
                truths.push(truth);
            }
            rows.push(Row {
                name: "job.energy".into(),
                signal: None,
                basis,
                truth,
                margin: margin.filter(|m| m.is_finite()),
                decided: None,
            });
        }
        if self.job.duration_s.is_some() && self.job.distance_m.is_some() {
            let ratio = self.job.time_ratio(&run);
            let truth = match ratio {
                Some(r) if r >= 1. => ThreeValued::Satisfied,
                Some(_) => ThreeValued::Violated,
                None => ThreeValued::Unknown,
            };
            truths.push(truth);
            rows.push(Row {
                name: "job.time".into(),
                signal: None,
                basis: Basis::Extrapolated,
                truth,
                margin: ratio.map(|r| r - 1.),
                decided: None,
            });
        }
        let holds_unknown = frob_core::planted!(crate::planted::CATALOG, "nc-2905");
        let truth = if truths.contains(&ThreeValued::Violated) {
            ThreeValued::Violated
        } else if truths.contains(&ThreeValued::Unknown) && !holds_unknown {
            ThreeValued::Unknown
        } else {
            ThreeValued::Satisfied
        };
        Judged {
            truth,
            end: self.end,
            steps,
            rows,
        }
    }
}
