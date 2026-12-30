//! One address per job. A worker loads, steps and drops its scene before
//! claiming another. File actuators and added servos take the same solo step.

use std::collections::BTreeSet;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use frob_core::addr::{WorldAddr, block, uniform_f32};
use frob_core::streams::{SCENE_FIELD, key};

use super::{
    ContactDim, LoadedRoboticsScene, Rational, RefereeRefusal, RefereeRefusalKind, RefereeScene,
    SceneOptions, SceneStep, finite, scale_friction, upstream,
};
use crate::motor::EnergyAccount;

/// Maximum concurrency for this reference tier under E0.
pub const MAX_WORKERS: usize =
    frob_core::envelope_escrow::EnvelopeLimits::e0_default().cores as usize;

/// Uniform intervals in multiplier units and generalized velocity units per second.
/// The endpoints may coincide, for example in controlled contact experiments.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Randomization {
    pub friction_scale: [f64; 2],
    pub mass_scale: [f64; 2],
    pub velocity_delta: [f64; 2],
}

impl Default for Randomization {
    fn default() -> Self {
        Self {
            friction_scale: [0.95, 1.05],
            mass_scale: [0.95, 1.05],
            velocity_delta: [-0.01, 0.01],
        }
    }
}

fn invalid(field: &'static str, reason: impl Into<String>) -> RefereeRefusal {
    RefereeRefusal::new(RefereeRefusalKind::InvalidParameter { field }, reason)
}

fn sample(
    address: WorldAddr,
    field: &'static str,
    component: u32,
    [lo, hi]: [f64; 2],
) -> Result<f64, RefereeRefusal> {
    let key = key::by_cell(address, SCENE_FIELD, component, field)
        .map_err(|_| invalid(field, "expected a named SCENE_FIELD stream"))?;
    Ok(lo + (hi - lo) * f64::from(uniform_f32(block(key)[0])))
}

impl Randomization {
    /// The unperturbed single-scene path.
    pub const NOMINAL: Self = Self {
        friction_scale: [1.0; 2],
        mass_scale: [1.0; 2],
        velocity_delta: [0.0; 2],
    };

    /// Validate before admission. An invalid range must never become a clamped draw.
    pub fn validate(self) -> Result<(), RefereeRefusal> {
        for (name, range, positive) in [
            ("friction_scale", self.friction_scale, true),
            ("mass_scale", self.mass_scale, true),
            ("velocity_delta", self.velocity_delta, false),
        ] {
            finite(name, &range)?;
            if range[0] > range[1]
                || !(range[1] - range[0]).is_finite()
                || (positive && range[0] <= 0.0)
            {
                let condition = if positive {
                    "0 < low <= high"
                } else {
                    "low <= high"
                };
                return Err(invalid(
                    name,
                    format!("{name} was {range:?}, expected {condition} and finite width"),
                ));
            }
        }
        Ok(())
    }

    /// Addressed perturbations are shared by every design assigned this world.
    pub fn draw(self, address: WorldAddr) -> Result<Draw, RefereeRefusal> {
        self.validate()?;
        Ok(Draw {
            address,
            friction: sample(address, "batch.friction", 0, self.friction_scale)?,
            mass: sample(address, "batch.mass", 0, self.mass_scale)?,
            velocity: self.velocity_delta,
        })
    }
}

/// Build-time draw. Resetting to a different world requires drawing and loading
/// again, since the floor and explicit contact pairs own copies of the material.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Draw {
    address: WorldAddr,
    friction: f64,
    mass: f64,
    velocity: [f64; 2],
}

impl Draw {
    #[must_use]
    pub fn friction_scale(self) -> f64 {
        self.friction
    }

    #[must_use]
    pub fn mass_scale(self) -> f64 {
        self.mass
    }

    /// The same draw with its friction multiplied once more, for a neighbour of a drawn world.
    pub fn times_friction(self, times: f64) -> Result<Self, RefereeRefusal> {
        let friction = self.friction * times;
        finite("friction_scale", &[friction])?;
        if friction <= 0.0 {
            let reason = format!("a friction of {friction} times that of the file");
            return Err(invalid("friction_scale", reason));
        }
        Ok(Self { friction, ..self })
    }

    /// Rescale the file's materials *before* an optional floor is paired with them.
    /// Preserve each link's center of mass and radius of gyration.
    pub fn load(
        self,
        xml: &str,
        is_mjcf: bool,
        options: &SceneOptions,
    ) -> Result<RefereeScene, RefereeRefusal> {
        if is_mjcf {
            self.scale_mass(RefereeScene::from_scaled_mjcf(xml, options, self.friction)?)
        } else {
            self.scale_urdf(RefereeScene::from_urdf(xml, options)?)
        }
    }

    pub(super) fn scale_urdf(
        self,
        mut scene: RefereeScene,
    ) -> Result<RefereeScene, RefereeRefusal> {
        scale_friction(&mut scene.scene, self.friction)?;
        self.scale_mass(scene)
    }

    pub(super) fn scale_mass(
        self,
        mut scene: RefereeScene,
    ) -> Result<RefereeScene, RefereeRefusal> {
        if self.mass != 1.0 {
            let world = &mut scene.scene.world;
            for link in 0..world.model().link_count() {
                if world.model().links()[link].inertia().mass() > 0.0 {
                    world
                        .scale_link_mass_inertia_deferred(link, self.mass, self.mass)
                        .map_err(upstream)?;
                }
            }
            // `set_const` keeps the old subtree masses, and works in the engine's own reference pose, every joint at
            // zero, which the limits of a knee may forbid. This derives everything as for a freshly loaded scene.
            let model = Arc::clone(world.model());
            scene.facts.mass_kg = model.links().iter().map(|l| l.inertia().mass()).sum();
            finite("mass_kg", &[scene.facts.mass_kg])?;
            scene
                .scene
                .replace_model_preserving_topology(model)
                .map_err(upstream)?;
        }
        Ok(scene)
    }

    /// Apply after the keyframe, which can itself supply nonzero velocities.
    pub fn apply_velocity(self, scene: &mut RefereeScene) -> Result<(), RefereeRefusal> {
        if self.velocity == [0.0; 2] {
            return Ok(());
        }
        let world = &mut scene.scene.world;
        let q = world.qpos().to_vec();
        let mut v = world.qvel().to_vec();
        for (i, x) in v.iter_mut().enumerate() {
            let component = u32::try_from(i).map_err(|_| invalid("dof", "expected u32"))?;
            *x += sample(self.address, "batch.velocity", component, self.velocity)?;
        }
        finite("velocity", &v)?;
        world.reset_state(0.0, &q, &v).map_err(upstream)?;
        scene.start_motors()
    }
}

/// What acts on the robot of one world, step by step.
pub trait BatchControl: Send {
    /// Decide from the scene as it is, and step it.
    fn step(&mut self, scene: &mut RefereeScene, h: Rational) -> Result<SceneStep, RefereeRefusal>;

    /// Called once after the last step of a world that completed.
    fn end(&mut self, _scene: &mut RefereeScene) -> Result<(), RefereeRefusal> {
        Ok(())
    }
}

/// The same values at every tick.
impl BatchControl for Vec<f64> {
    fn step(&mut self, scene: &mut RefereeScene, h: Rational) -> Result<SceneStep, RefereeRefusal> {
        scene.step(self, h)
    }
}

/// One independent scene and what controls it.
pub struct BatchInput<C = Vec<f64>> {
    pub design_id: String,
    pub address: WorldAddr,
    pub scene: RefereeScene,
    pub control: C,
}

/// A bad row remains part of the population. Bad ticks are one-based.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchStatus {
    Completed,
    Quarantined { tick: u64, error: RefereeRefusal },
    Refused { tick: u64, error: RefereeRefusal },
    Cancelled,
}

/// A terminal state digest on a failed row describes the state at the stop,
/// never a successful rollout or a replacement for the missing steps.
#[derive(Debug, Clone, PartialEq)]
pub struct BatchRow {
    pub design_id: String,
    pub address: WorldAddr,
    pub status: BatchStatus,
    pub steps: u64,
    pub contacts: u64,
    pub first_floor_friction: Option<f64>,
    pub initial_digest: String,
    pub terminal_digest: String,
    /// What the motors did, if the robot has any.
    pub energy: Option<EnergyAccount>,
}

impl BatchRow {
    fn new<C>(input: &BatchInput<C>) -> Self {
        let initial_digest = input.scene.state_digest();
        Self {
            design_id: input.design_id.clone(),
            address: input.address,
            status: BatchStatus::Completed,
            steps: 0,
            contacts: 0,
            first_floor_friction: None,
            terminal_digest: initial_digest.clone(),
            initial_digest,
            energy: None,
        }
    }

    fn close(&mut self, scene: &RefereeScene) {
        self.terminal_digest = scene.state_digest();
        self.energy = scene.energy_account().cloned();
    }

    fn active(&self) -> bool {
        self.status == BatchStatus::Completed
    }

    fn stop(&mut self, tick: u64, error: RefereeRefusal) {
        self.status = match error.kind {
            RefereeRefusalKind::NonFinite { .. } | RefereeRefusalKind::Upstream => {
                BatchStatus::Quarantined { tick, error }
            }
            _ => BatchStatus::Refused { tick, error },
        };
    }

    fn observe(&mut self, scene: &LoadedRoboticsScene, tick: u64, contacts: usize) {
        let world = &scene.world;
        if let Err(error) = finite("qpos", world.qpos())
            .and_then(|()| finite("qvel", world.qvel()))
            .and_then(|()| finite("activation", &scene.actuator_activations()))
        {
            self.stop(tick, error);
            return;
        }
        self.steps += 1;
        self.contacts += contacts as u64;
        if self.first_floor_friction.is_none() {
            self.first_floor_friction = world
                .last_contacts()
                .iter()
                .find(|c| c.link_a.is_some() != c.link_b.is_some())
                .map(|c| {
                    if c.condim == ContactDim::Normal1 {
                        0.0
                    } else {
                        c.friction[0]
                    }
                });
        }
    }
}

/// The two durations measure wall time with at least one worker in that phase.
/// They can overlap when one worker loads while another steps.
#[derive(Debug)]
pub struct BatchRun<C = Vec<f64>> {
    pub rows: Vec<BatchRow>,
    /// The control of each row's world after its last step.
    pub controls: Vec<C>,
    pub loading: Duration,
    pub stepping: Duration,
}

/// Preserve the caller's typed error if a scene cannot be constructed.
/// A step refusal, in contrast, belongs to its row in a successful batch.
#[derive(Debug)]
pub enum BatchError<E> {
    Load(E),
    Referee(RefereeRefusal),
}

struct TimedRow<C> {
    index: usize,
    row: BatchRow,
    control: C,
    loading: (Instant, Instant),
    stepping: (Instant, Instant),
}

fn busy_time(mut intervals: Vec<(Instant, Instant)>) -> Duration {
    intervals.sort_unstable();
    let Some(&(mut end, _)) = intervals.first() else {
        return Duration::ZERO;
    };
    let mut busy = Duration::ZERO;
    for (start, stop) in intervals {
        busy += stop.saturating_duration_since(start.max(end));
        end = end.max(stop);
    }
    busy
}

fn start_workers<H>(
    count: usize,
    end: &AtomicUsize,
    mut start: impl FnMut() -> std::io::Result<H>,
) -> (Vec<H>, std::io::Result<()>) {
    let mut handles = Vec::with_capacity(count);
    for _ in 0..count {
        match start() {
            Ok(handle) => handles.push(handle),
            Err(error) => {
                // Stop assigning worlds before waiting for any existing
                // workers. Retain their handles so we can join them all.
                end.store(0, Ordering::Relaxed);
                return (handles, Err(error));
            }
        }
    }
    (handles, Ok(()))
}

/// A bounded pool for independent episodes. The loader receives the original
/// index, never a thread or slot id. A reset calls the loader again.
pub struct RefereeBatch {
    worlds: usize,
    workers: usize,
}

impl RefereeBatch {
    pub fn new(worlds: usize, workers: usize) -> Result<Self, RefereeRefusal> {
        if !(1..=MAX_WORKERS).contains(&workers) {
            return Err(invalid(
                "workers",
                format!("observed {workers}, expected 1..={MAX_WORKERS}"),
            ));
        }
        if worlds == 0 {
            return Err(invalid("worlds", "observed 0, expected at least one world"));
        }
        Ok(Self { worlds, workers })
    }

    /// Return every admitted address in input order, even on cancellation.
    /// Only a loader or worker failure aborts the whole operation.
    pub fn run<E: Send, C: BatchControl>(
        self,
        h: Rational,
        ticks: u64,
        load: impl Fn(usize) -> Result<BatchInput<C>, E> + Sync,
        cancelled: impl Fn() -> bool + Sync,
    ) -> Result<BatchRun<C>, BatchError<E>> {
        self.run_with_progress(h, ticks, load, cancelled, |_| {})
    }

    /// Like [`Self::run`], additionally reporting each loaded world's exact [`BatchRow::steps`]
    /// once after stepping finishes, before any sibling load error discards partial rows.
    pub fn run_with_progress<E: Send, C: BatchControl>(
        self,
        h: Rational,
        ticks: u64,
        load: impl Fn(usize) -> Result<BatchInput<C>, E> + Sync,
        cancelled: impl Fn() -> bool + Sync,
        on_world_steps: impl Fn(u64) + Sync,
    ) -> Result<BatchRun<C>, BatchError<E>> {
        if h.to_f64().is_none() {
            return Err(BatchError::Referee(RefereeRefusal::new(
                RefereeRefusalKind::InvalidStep,
                "expected a positive step duration",
            )));
        }
        if ticks == 0 {
            return Err(BatchError::Referee(invalid(
                "ticks",
                "observed 0, expected at least one tick",
            )));
        }
        let next = AtomicUsize::new(0);
        let end = AtomicUsize::new(self.worlds);
        let worker = || {
            let mut mine = Vec::new();
            loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= end.load(Ordering::Relaxed) {
                    break;
                }
                let started = Instant::now();
                let mut input = match load(index) {
                    Ok(input) => input,
                    Err(error) => {
                        // No later jobs are needed. Earlier addresses already
                        // claimed by another worker still decide the first fault.
                        end.fetch_min(index, Ordering::Relaxed);
                        return Err((index, error));
                    }
                };
                let loaded = Instant::now();
                let mut row = BatchRow::new(&input);
                let stepping = Instant::now();
                let unseen = |_, _: &mut RefereeScene, _: &SceneStep| ControlFlow::Continue(());
                step_world(&mut input, &mut row, h, ticks, &cancelled, unseen);
                let stopped = Instant::now();
                on_world_steps(row.steps);
                row.close(&input.scene);
                mine.push(TimedRow {
                    index,
                    row,
                    control: input.control,
                    loading: (started, loaded),
                    stepping: (stepping, stopped),
                });
            }
            Ok(mine)
        };
        let mut timed = thread::scope(|scope| {
            let (handles, started) = start_workers(self.workers.min(self.worlds), &end, || {
                thread::Builder::new().spawn_scoped(scope, worker)
            });
            let mut rows = Vec::new();
            let mut failure: Option<(usize, E)> = None;
            let mut panicked = false;
            for handle in handles {
                match handle.join() {
                    Ok(Ok(group)) => rows.extend(group),
                    Ok(Err((index, error))) => {
                        if failure.as_ref().is_none_or(|(earlier, _)| index < *earlier) {
                            failure = Some((index, error));
                        }
                    }
                    Err(_) => panicked = true,
                }
            }
            started.map_err(|e| BatchError::Referee(upstream(e)))?;
            if panicked {
                return Err(BatchError::Referee(upstream("batch worker panicked")));
            }
            match failure {
                Some((_, error)) => Err(BatchError::Load(error)),
                None => Ok(rows),
            }
        })?;
        timed.sort_unstable_by_key(|r| r.index);
        let mut keys = BTreeSet::new();
        for item in &timed {
            let row = &item.row;
            if row.design_id.is_empty() || !keys.insert((&row.design_id, row.address)) {
                return Err(BatchError::Referee(invalid(
                    "design_id",
                    format!(
                        "expected distinct nonempty design/address pairs, got {:?} at {:?}",
                        row.design_id, row.address
                    ),
                )));
            }
        }
        let loading = busy_time(timed.iter().map(|r| r.loading).collect());
        let stepping = busy_time(timed.iter().map(|r| r.stepping).collect());
        let (rows, controls) = timed.into_iter().map(|r| (r.row, r.control)).unzip();
        Ok(BatchRun {
            rows,
            controls,
            loading,
            stepping,
        })
    }
}

/// Runs one scene on this thread, exactly as a [`RefereeBatch`] would. `see` gets every step that went well, counted from
/// 1, and ends the run early by breaking off. The scene stays with the caller.
pub fn run_alone<C: BatchControl>(
    input: &mut BatchInput<C>,
    h: Rational,
    ticks: u64,
    cancelled: &(impl Fn() -> bool + ?Sized),
    see: impl FnMut(u64, &mut RefereeScene, &SceneStep) -> ControlFlow<()>,
) -> BatchRow {
    let mut row = BatchRow::new(input);
    step_world(input, &mut row, h, ticks, cancelled, see);
    row.close(&input.scene);
    row
}

fn step_world<C: BatchControl>(
    input: &mut BatchInput<C>,
    row: &mut BatchRow,
    h: Rational,
    ticks: u64,
    cancelled: &(impl Fn() -> bool + ?Sized),
    mut see: impl FnMut(u64, &mut RefereeScene, &SceneStep) -> ControlFlow<()>,
) {
    for tick in 1..=ticks {
        if cancelled() {
            row.status = BatchStatus::Cancelled;
            break;
        }
        match input.control.step(&mut input.scene, h) {
            Ok(report) => {
                row.observe(&input.scene.scene, tick, report.contacts);
                if row.active() && see(tick, &mut input.scene, &report).is_break() {
                    break;
                }
            }
            Err(error)
                if matches!(error.kind, RefereeRefusalKind::ContactPair { .. })
                    && frob_core::planted!(crate::planted::CATALOG, "nc-2874") =>
            {
                row.observe(&input.scene.scene, tick, 0);
            }
            Err(error) => row.stop(tick, error),
        }
        if !row.active() {
            break;
        }
    }
    if row.active()
        && let Err(error) = input.control.end(&mut input.scene)
    {
        row.stop(ticks, error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_start_stops_assignments_before_joining_the_first_worker() {
        let end = AtomicUsize::new(256);
        let gate = std::sync::Mutex::new(());
        thread::scope(|scope| {
            let paused = gate.lock().unwrap();
            let mut attempts = 0;
            let (handles, started) = start_workers(4, &end, || {
                attempts += 1;
                if attempts > 1 {
                    return Err(std::io::ErrorKind::WouldBlock.into());
                }
                thread::Builder::new().spawn_scoped(scope, || {
                    let _guard = gate.lock().unwrap();
                    end.load(Ordering::Relaxed)
                })
            });
            drop(paused);
            assert_eq!(started.unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
            assert_eq!(attempts, 2);
            assert_eq!(handles.len(), 1);
            for worker in handles {
                assert_eq!(worker.join().unwrap(), 0);
            }
        });
    }

    #[test]
    fn busy_time_counts_parallel_steps_once_and_omits_loading_gaps() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let times = vec![
            (at(9), at(12)),
            (at(0), at(4)),
            (at(1), at(3)),
            (at(2), at(5)),
        ];
        assert_eq!(busy_time(times), Duration::from_secs(8));
        assert_eq!(busy_time(Vec::new()), Duration::ZERO);
    }

    fn box_input(world: u32, control: f64) -> BatchInput {
        let xml = r#"<mujoco><option timestep="0.002" cone="elliptic"/>
          <worldbody>
            <geom name="floor" type="plane" size="0 0 1" friction="0.4 0.005 0.0001"/>
            <body name="box" pos="0 0 0.15">
              <joint name="z" type="slide" axis="0 0 1" damping="0.1"/>
              <geom type="box" size="0.1 0.1 0.05" mass="1" friction="0.4 0.005 0.0001"/>
            </body>
          </worldbody>
          <actuator><motor joint="z" gear="1"/></actuator>
        </mujoco>"#;
        let address = WorldAddr::recorded(543, world, 0);
        let draw = Randomization::NOMINAL.draw(address).unwrap();
        let scene = draw.load(xml, true, &SceneOptions::default()).unwrap();
        BatchInput {
            design_id: "box".to_owned(),
            address,
            scene,
            control: vec![control],
        }
    }

    #[test]
    fn run_with_progress_stops_loading_on_abort_and_counts_exact_steps() {
        use std::sync::atomic::{AtomicBool, AtomicU64};
        use std::sync::{Condvar, Mutex};

        let h = Rational::from_raw(1, 500);

        // 1. Completed world (5 steps) + partially stopped world (2 steps) + aborted load:
        //    later worlds 2 and 3 are never loaded and observed_steps is exact (7).
        {
            let loaded = Mutex::new(Vec::new());
            let observed = AtomicU64::new(0);
            let polls = AtomicUsize::new(0);
            let expired = AtomicBool::new(false);
            let res = RefereeBatch::new(4, 1).unwrap().run_with_progress(
                h,
                5,
                |index| {
                    if expired.load(Ordering::Acquire) {
                        return Err("budget");
                    }
                    loaded.lock().unwrap().push(index);
                    Ok(box_input(u32::try_from(index).unwrap(), 0.25))
                },
                || {
                    // World 0 polls 1..=5 (completes); world 1 polls 6..=7 (2 steps), poll 8 stops.
                    let n = polls.fetch_add(1, Ordering::AcqRel) + 1;
                    if n >= 8 {
                        expired.store(true, Ordering::Release);
                        true
                    } else {
                        false
                    }
                },
                |steps| {
                    observed.fetch_add(steps, Ordering::Relaxed);
                },
            );
            assert!(matches!(res, Err(BatchError::Load("budget"))));
            assert_eq!(*loaded.lock().unwrap(), vec![0, 1]);
            assert_eq!(observed.load(Ordering::Relaxed), 7);
        }

        // 2. Completed world (5 steps) + quarantined world (NaN control rejected pre-advance,
        //    0 valid steps) + failed load at world 2: observed_steps is exact 5, never 6.
        {
            let observed = AtomicU64::new(0);
            let res = RefereeBatch::new(3, 1).unwrap().run_with_progress(
                h,
                5,
                |index| match index {
                    0 => Ok(box_input(0, 0.25)),
                    1 => Ok(box_input(1, f64::NAN)),
                    _ => Err("real-load-fault"),
                },
                || false,
                |steps| {
                    observed.fetch_add(steps, Ordering::Relaxed);
                },
            );
            assert!(matches!(res, Err(BatchError::Load("real-load-fault"))));
            assert_eq!(observed.load(Ordering::Relaxed), 5);
        }

        // 3. Multi-worker: completed world 0 (5 steps) + earlier real fault at world 1 beats
        //    a later budget abort at world 2, preserves exact 5 steps, and never loads world 3.
        //    Uses one Mutex of phase flags with bounded Condvar::wait_timeout_while so any
        //    spawn or load failure exits promptly with a specific diagnostic.
        {
            #[derive(Default)]
            struct Phase {
                entered: [bool; 2],
                world0_done: bool,
                world1_expired: bool,
                aborted: bool,
            }
            const WAIT_LIMIT: Duration = Duration::from_secs(5);
            let phase = (Mutex::new(Phase::default()), Condvar::new());
            let abort_phase = || {
                let (lock, cvar) = &phase;
                lock.lock().unwrap().aborted = true;
                cvar.notify_all();
            };
            let wait_for = |label: &'static str, pred: fn(&Phase) -> bool| -> Result<(), String> {
                let (lock, cvar) = &phase;
                let guard = lock.lock().unwrap();
                let (guard, timeout) = cvar
                    .wait_timeout_while(guard, WAIT_LIMIT, |p| !pred(p) && !p.aborted)
                    .unwrap();
                if pred(&guard) {
                    Ok(())
                } else {
                    Err(format!(
                        "bounded handshake `{label}` failed (timed_out={}, aborted={}, entered={:?}, world0_done={}, world1_expired={})",
                        timeout.timed_out(),
                        guard.aborted,
                        guard.entered,
                        guard.world0_done,
                        guard.world1_expired,
                    ))
                }
            };

            let loaded = Mutex::new(Vec::new());
            let observed = AtomicU64::new(0);
            let expired = AtomicBool::new(false);
            let handshake_err = Mutex::new(None::<String>);
            let res = RefereeBatch::new(4, 2).unwrap().run_with_progress(
                h,
                5,
                |index| match index {
                    0 => {
                        loaded.lock().unwrap().push(0);
                        {
                            let (lock, cvar) = &phase;
                            lock.lock().unwrap().entered[0] = true;
                            cvar.notify_all();
                        }
                        if let Err(msg) = wait_for("world-0-peer-entered", |p| p.entered[1]) {
                            abort_phase();
                            *handshake_err.lock().unwrap() = Some(msg);
                            return Err("handshake-timeout-0");
                        }
                        Ok(box_input(0, 0.25))
                    }
                    1 => {
                        loaded.lock().unwrap().push(1);
                        {
                            let (lock, cvar) = &phase;
                            lock.lock().unwrap().entered[1] = true;
                            cvar.notify_all();
                        }
                        if let Err(msg) = wait_for("world-1-after-world-0-steps", |p| p.world0_done)
                        {
                            abort_phase();
                            *handshake_err.lock().unwrap() = Some(msg);
                            return Err("handshake-timeout-1");
                        }
                        expired.store(true, Ordering::Release);
                        {
                            let (lock, cvar) = &phase;
                            lock.lock().unwrap().world1_expired = true;
                            cvar.notify_all();
                        }
                        Err("real-fault-1")
                    }
                    _ => {
                        if expired.load(Ordering::Acquire) {
                            return Err("budget-2");
                        }
                        loaded.lock().unwrap().push(index);
                        Ok(box_input(u32::try_from(index).unwrap(), 0.25))
                    }
                },
                || false,
                |steps| {
                    observed.fetch_add(steps, Ordering::Relaxed);
                    {
                        let (lock, cvar) = &phase;
                        lock.lock().unwrap().world0_done = true;
                        cvar.notify_all();
                    }
                    if let Err(msg) =
                        wait_for("world-0-after-world-1-expired", |p| p.world1_expired)
                    {
                        abort_phase();
                        *handshake_err.lock().unwrap() = Some(msg);
                    }
                },
            );
            if let Some(msg) = handshake_err.lock().unwrap().take() {
                panic!("concurrent handshake failed: {msg}");
            }
            assert!(matches!(res, Err(BatchError::Load("real-fault-1"))));
            assert_eq!(observed.load(Ordering::Relaxed), 5);
            let seen = loaded.lock().unwrap();
            assert!(!seen.contains(&2));
            assert!(!seen.contains(&3));
        }

        // 4. Ordinary caller cancellation without load abort loads every world and preserves
        //    canonical address ordering and initial_digest == terminal_digest.
        {
            let observed = AtomicU64::new(0);
            let run = RefereeBatch::new(3, 2)
                .unwrap()
                .run_with_progress(
                    h,
                    5,
                    |index| Ok::<_, &str>(box_input(u32::try_from(index).unwrap(), 0.25)),
                    || true,
                    |steps| {
                        observed.fetch_add(steps, Ordering::Relaxed);
                    },
                )
                .unwrap();
            assert_eq!(observed.load(Ordering::Relaxed), 0);
            assert_eq!(run.rows.len(), 3);
            for (world, row) in run.rows.iter().enumerate() {
                assert_eq!(row.address.world as usize, world);
                assert_eq!(row.status, BatchStatus::Cancelled);
                assert_eq!(row.steps, 0);
                assert_eq!(row.initial_digest, row.terminal_digest);
            }
        }
    }
}
