//! Run a [`Job`] (`N33c-12`).
//!
//! An in-process caller and the worker process both use [`Rollout`], so their chunks can differ only if
//! the process boundary changes something.
//!
//! State is sampled after every `sample_every`-th step, counted from the start of the job, and a
//! zero-step job is sampled once at its initial states. A chunk's columns follow the job's outputs. Each
//! column holds, for every sample and then every world:
//!
//! | Output | Values |
//! |---|---|
//! | `state:q`, `state:v` | positions and velocities in the engine's coordinates |
//! | `state:qdd` | accelerations in that state under the controls last applied, contact-free robots only |
//! | `digests` | the 32-byte state digest of [`crate::referee`] |
//! | `energy-ledger` | the [`StepEnergy`] terms in declaration order, summed since the last sample; the kinetic energy is the present one. A zero-step job has no rows |
//!
//! `events` lists what the import changed in a robot file, and when two links, or a link and the fixed
//! world, start and stop pushing on each other. The seeds are part of the job's identity only: nothing
//! here draws random numbers.
//!
//! Determinism: the same bits for the same job on the same platform and build.

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use frob_core::canon::{CanonError, CanonWriter};
use frob_core::id::Blake3;

use crate::job::content::{RobotFile, Setup, bad, read_numbers, write_numbers};
use crate::job::{Block, Chunk, Control, Job, Output, Partition, wire};
use crate::referee::profile::ContactProfile;
use crate::referee::scene::{RefereeScene, SceneOptions, StepEnergy};
use crate::referee::{
    InProcRefereeDynamics, Rational, RefereeDynamics, RefereeModel, RefereeRefusal,
    RefereeRefusalKind, RefereeState, digest,
};

/// A job on its way through its steps.
pub struct Rollout<'a> {
    job: &'a Job,
    job_hash: Blake3,
    partition: Partition,
    h: Rational,
    worlds: Vec<World>,
    /// One row of `inputs` values per step.
    schedule: Vec<f64>,
    inputs: usize,
    /// The chunk under way and the next step.
    index: u64,
    step: u64,
    /// Of the chunk under way.
    columns: Vec<Vec<u8>>,
    events: Vec<Event>,
}

struct World {
    engine: Engine,
    touching: BTreeSet<Pair>,
    energy: Option<StepEnergy>,
}

enum Engine {
    Free {
        model: Box<RefereeModel>,
        state: RefereeState,
    },
    Scene(Box<RefereeScene>),
}

/// Two links in contact. `None` is the fixed world.
type Pair = [Option<u32>; 2];

enum Event {
    Import {
        note: &'static str,
        item: String,
        detail: String,
    },
    Contact {
        begins: bool,
        step: u64,
        world: usize,
        links: [Option<String>; 2],
    },
}

const DYNAMICS: InProcRefereeDynamics = InProcRefereeDynamics::new();

impl<'a> Rollout<'a> {
    /// Load the robot and place it in the job's initial states. No step is taken.
    ///
    /// # Errors
    ///
    /// The job's blocks do not fit its robot, it asks for something this build does not offer, or the
    /// engine refuses the robot.
    pub fn start(job: &'a Job) -> Result<Self, RefereeRefusal> {
        let job_hash = job.hash().map_err(|e| bad("outputs", e))?;
        let setup = Setup::from_blocks(&job.model, &job.scene)?;
        let states = read_numbers("initial_states", &job.initial_states)?;

        let mut events = Vec::new();
        let first = Engine::load(&setup)?;
        if let Engine::Scene(scene) = &first {
            events.extend(scene.import_notes().iter().map(|n| Event::Import {
                note: n.kind,
                item: n.item.clone(),
                detail: n.detail.clone(),
            }));
        }
        let (nq, nv, inputs) = first.sizes();
        let width = nq + nv;
        if states.is_empty() || states.len() % width != 0 {
            return Err(bad(
                "initial_states",
                format!(
                    "{} numbers; each world of this robot has {nq} positions and {nv} velocities",
                    states.len()
                ),
            ));
        }
        let mut worlds = Vec::new();
        let mut spare = Some(first);
        for state in states.chunks_exact(width) {
            let mut engine = match spare.take() {
                Some(engine) => engine,
                None => Engine::load(&setup)?,
            };
            let (q, v) = state.split_at(nq);
            engine.place(RefereeState {
                q: q.to_vec(),
                v: v.to_vec(),
            })?;
            worlds.push(World {
                engine,
                touching: BTreeSet::new(),
                energy: None,
            });
        }

        let Control::Schedule(schedule) = &job.control else {
            return Err(bad(
                "control",
                "this build evaluates no controller programs; send a schedule",
            ));
        };
        let schedule = read_numbers("control", schedule)?;
        let rows = job.horizon.max(1);
        if rows.checked_mul(inputs as u64) != Some(schedule.len() as u64) {
            return Err(bad(
                "control",
                format!(
                    "{} numbers; {rows} rows of {inputs} are needed",
                    schedule.len()
                ),
            ));
        }

        let [num, den] = job.cadence.dt();
        let rollout = Self {
            job,
            job_hash,
            partition: job.partition(),
            h: Rational::from_raw(num.get(), den.get()),
            worlds,
            schedule,
            inputs,
            index: 0,
            step: 0,
            columns: vec![Vec::new(); job.outputs.len()],
            events,
        };
        rollout.check_outputs(nq, nv)?;
        Ok(rollout)
    }

    /// Every output is on offer, and the largest chunk fits a frame.
    fn check_outputs(&self, nq: usize, nv: usize) -> Result<(), RefereeRefusal> {
        let free = matches!(self.worlds[0].engine, Engine::Free { .. });
        let mut sample = 0;
        for output in &self.job.outputs {
            sample += match output {
                Output::State(column) => match column.as_str() {
                    "q" => 8 * nq,
                    "v" => 8 * nv,
                    "qdd" if free => 8 * nv,
                    _ => {
                        return Err(RefereeRefusal::new(
                            RefereeRefusalKind::UnknownName {
                                what: "state column",
                            },
                            format!("this robot has no state column `{column}`"),
                        ));
                    }
                },
                Output::Digests => Blake3::LEN,
                Output::EnergyLedger => 7 * 8,
                Output::Events => 0,
            };
        }
        let cadence = &self.job.cadence;
        let steps = cadence.chunk_steps().get().min(self.job.horizon);
        let samples = steps / cadence.sample_every() + 1;
        let bytes = samples.saturating_mul((sample * self.worlds.len()) as u64);
        if bytes > u64::from(wire::MAX_FRAME_BYTES) {
            return Err(bad(
                "cadence",
                format!("a chunk of {bytes} bytes does not fit a frame; use fewer steps per chunk"),
            ));
        }
        Ok(())
    }

    /// All chunks have been handed over.
    #[must_use]
    pub const fn is_finished(&self) -> bool {
        self.index == self.partition.count()
    }

    /// Take the next step and return the chunk it completes, if any. A zero-step job returns its one
    /// chunk at once. Nothing happens after the last chunk.
    ///
    /// # Errors
    ///
    /// The engine refuses the step. The job is then over: no later call can repair it.
    pub fn advance(&mut self) -> Result<Option<Chunk>, RefereeRefusal> {
        let Some(extent) = self.partition.extent(self.index) else {
            return Ok(None);
        };
        let row = self.step as usize * self.inputs;
        let control = &self.schedule[row..row + self.inputs];
        if extent.steps == 0 {
            sample(&self.job.outputs, &self.worlds, control, &mut self.columns)?;
        } else {
            for (index, world) in self.worlds.iter_mut().enumerate() {
                world.step(control, self.h)?;
                world.note_contacts(self.step, index, &mut self.events);
            }
            let step = self.step;
            self.step += 1;
            if self
                .step
                .is_multiple_of(self.job.cadence.sample_every().get())
            {
                sample(&self.job.outputs, &self.worlds, control, &mut self.columns)?;
                for world in &mut self.worlds {
                    world.energy = None;
                }
            }
            if extent.last_step() != Some(step) {
                return Ok(None);
            }
        }

        let columns = self.columns.iter_mut().flat_map(|c| c.drain(..)).collect();
        let events = if self.job.outputs.contains(&Output::Events) {
            write_events(&self.events)
        } else {
            Ok(Block(b"[]".to_vec()))
        };
        self.events.clear();
        self.index += 1;
        let chunk = events
            .map_err(Into::into)
            .and_then(|events| Chunk::new(self.job_hash, extent, Block(columns), events))
            .map_err(|e| RefereeRefusal::new(RefereeRefusalKind::Upstream, e.to_string()))?;
        Ok(Some(chunk))
    }
}

impl Engine {
    fn load(setup: &Setup) -> Result<Self, RefereeRefusal> {
        let (robot, ground, profile, effort_servos) = match setup {
            Setup::Catalog(robot) => {
                let model = Box::new(DYNAMICS.catalog_model(*robot)?);
                let state = DYNAMICS.reference_state(&model);
                return Ok(Self::Free { model, state });
            }
            Setup::Scene {
                robot,
                ground,
                profile,
                effort_servos,
            } => (robot, ground, profile, effort_servos),
        };
        let profile = ContactProfile::named(profile).ok_or_else(|| {
            RefereeRefusal::new(
                RefereeRefusalKind::UnknownName {
                    what: "contact profile",
                },
                format!("there is no contact profile `{profile}`"),
            )
        })?;
        let mut options = SceneOptions {
            profile,
            floating_base: false,
        };
        let mut scene = match robot {
            RobotFile::Mjcf(text) => RefereeScene::from_mjcf(text, &options),
            RobotFile::Urdf {
                text,
                floating_base,
            } => {
                options.floating_base = *floating_base;
                RefereeScene::from_urdf(text, &options)
            }
        }?;
        if let Some(ground) = ground {
            scene.add_ground(ground.z_m, ground.friction)?;
        }
        if *effort_servos {
            scene.add_effort_servos()?;
        }
        Ok(Self::Scene(Box::new(scene)))
    }

    /// Positions, velocities and control inputs.
    fn sizes(&self) -> (usize, usize, usize) {
        match self {
            Self::Free { model, .. } => {
                let facts = DYNAMICS.describe(model);
                (
                    facts.nq as usize,
                    facts.nv as usize,
                    facts.actuators as usize,
                )
            }
            Self::Scene(scene) => {
                let facts = scene.facts();
                (facts.nq as usize, facts.nv as usize, facts.controls.len())
            }
        }
    }

    fn place(&mut self, state: RefereeState) -> Result<(), RefereeRefusal> {
        match self {
            Self::Free { state: now, .. } => {
                if let Some(at) = state.q.iter().position(|x| !x.is_finite()) {
                    return Err(RefereeRefusal::non_finite("q", at));
                }
                if let Some(at) = state.v.iter().position(|x| !x.is_finite()) {
                    return Err(RefereeRefusal::non_finite("v", at));
                }
                *now = state;
                Ok(())
            }
            Self::Scene(scene) => scene.start_from(&state),
        }
    }
}

impl World {
    fn step(&mut self, control: &[f64], h: Rational) -> Result<(), RefereeRefusal> {
        let step = match &mut self.engine {
            Engine::Free { model, state } => {
                let (next, energy) = DYNAMICS.step_free_with_energy(model, state, control, h)?;
                *state = next;
                energy
            }
            Engine::Scene(scene) => scene.step(control, h)?.energy,
        };
        self.energy = Some(match self.energy {
            None => step,
            Some(sum) => StepEnergy {
                kinetic: step.kinetic,
                stored_change: sum.stored_change + step.stored_change,
                external_work: sum.external_work + step.external_work,
                constraint_work: sum.constraint_work + step.constraint_work,
                dissipated: sum.dissipated + step.dissipated,
                numerical_loss: sum.numerical_loss + step.numerical_loss,
                residual: sum.residual + step.residual,
            },
        });
        Ok(())
    }

    fn note_contacts(&mut self, step: u64, world: usize, events: &mut Vec<Event>) {
        let Engine::Scene(scene) = &self.engine else {
            return;
        };
        let now: BTreeSet<Pair> = scene
            .contacts()
            .iter()
            .filter(|c| c.normal_force_n > 0.0)
            .map(|c| [c.link_a, c.link_b])
            .collect();
        let names = &scene.facts().link_names;
        for pair in now.symmetric_difference(&self.touching) {
            events.push(Event::Contact {
                begins: now.contains(pair),
                step,
                world,
                links: pair.map(|link| link.and_then(|i| names.get(i as usize)).cloned()),
            });
        }
        self.touching = now;
    }

    fn write(
        &self,
        output: &Output,
        control: &[f64],
        to: &mut Vec<u8>,
    ) -> Result<(), RefereeRefusal> {
        match (output, &self.engine) {
            (Output::Events, _) => {}
            (Output::EnergyLedger, _) => {
                if let Some(e) = &self.energy {
                    let terms = [
                        e.kinetic,
                        e.stored_change,
                        e.external_work,
                        e.constraint_work,
                        e.dissipated,
                        e.numerical_loss,
                        e.residual,
                    ];
                    write_numbers(to, &terms);
                }
            }
            (Output::Digests, Engine::Free { model, state }) => {
                let links = DYNAMICS.describe(model).links;
                to.extend(digest::state_digest_bytes(links, &state.q, &state.v));
            }
            (Output::Digests, Engine::Scene(scene)) => {
                let digest = Blake3::from_hex(&scene.state_digest()).map_err(|e| {
                    RefereeRefusal::new(RefereeRefusalKind::Upstream, e.to_string())
                })?;
                to.extend(digest.as_bytes());
            }
            (Output::State(column), Engine::Free { model, state }) if column == "qdd" => {
                write_numbers(to, &DYNAMICS.forward_dynamics(model, state, control)?);
            }
            (Output::State(column), Engine::Free { state, .. }) => {
                write_numbers(to, if column == "q" { &state.q } else { &state.v });
            }
            (Output::State(column), Engine::Scene(scene)) => {
                let state = scene.state();
                write_numbers(to, if column == "q" { &state.q } else { &state.v });
            }
        }
        Ok(())
    }
}

fn sample(
    outputs: &[Output],
    worlds: &[World],
    control: &[f64],
    columns: &mut [Vec<u8>],
) -> Result<(), RefereeRefusal> {
    for (output, column) in outputs.iter().zip(columns) {
        for world in worlds {
            world.write(output, control, column)?;
        }
    }
    Ok(())
}

fn write_events(events: &[Event]) -> Result<Block, CanonError> {
    let mut writer = CanonWriter::new();
    writer.value()?.array(|a| {
        events.iter().try_for_each(|event| {
            a.push_object(|o| match event {
                Event::Import { note, item, detail } => {
                    o.str("detail", detail)?;
                    o.str("item", item)?;
                    o.str("kind", "import-note")?;
                    o.str("note", note)
                }
                Event::Contact {
                    begins,
                    step,
                    world,
                    links,
                } => {
                    let kind = ["contact-end", "contact-begin"][usize::from(*begins)];
                    o.str("kind", kind)?;
                    o.array("links", |l| {
                        for link in links {
                            match link {
                                Some(name) => l.push_str(name),
                                None => l.push_null(),
                            }
                        }
                        Ok(())
                    })?;
                    o.member("step", |v| wire::write_whole(v, *step))?;
                    o.member("world", |v| wire::write_whole(v, *world as u64))
                }
            })
        })
    })?;
    Ok(Block(writer.finish()?.as_bytes().to_vec()))
}

/// Run a whole job in this process.
///
/// # Errors
///
/// As [`Rollout::start`] and [`Rollout::advance`].
pub fn run(job: &Job) -> Result<Vec<Chunk>, RefereeRefusal> {
    let mut rollout = Rollout::start(job)?;
    let mut chunks = Vec::new();
    while !rollout.is_finished() {
        chunks.extend(rollout.advance()?);
    }
    Ok(chunks)
}
