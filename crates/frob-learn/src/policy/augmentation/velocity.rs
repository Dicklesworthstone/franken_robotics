//! Native CPU comparison on the planar four-foot velocity task. This
//! is a short deterministic experiment with an explicit dynamical model.
//! It cannot stand in for a free-base or cross-backend qualification.
//!
//! All optimizer updates and validation views are sealed before final
//! evaluation. Training prefixes, physical failures and network work
//! remain separately inspectable at every checkpoint.
use super::admission::Measurement;
use super::{
    ActorCritic, Admission, Axis, Config, Error, MlpPolicy, Report, Sample, Trainer, Tying,
};
#[cfg(feature = "frontier-equivariant")]
use crate::policy::equivariant::velocity::{Coordinates, shape};
use crate::{GaeConfig, RolloutBuffer, Transition, compute_gae};
pub use frob_algebra::group::quad::{Cohort, observations};
use frob_core::addr::WorldAddr;
use frob_core::id::{Blake3, hash_blob};
use frob_core::proof::CanonicalEncoder;
use frob_core::qty::{Length, Time};
use frob_spec::VerdictKind;
use std::time::{Duration, Instant};

mod cohort;
#[cfg(feature = "diagnostic-overrides")]
mod diagnostic;
#[cfg(feature = "diagnostic-overrides")]
pub use diagnostic::{
    Diagnostic, DiagnosticPoint, M_LABEL, diagnostic_arm_m, diagnostic_arm_m_with_development,
};
mod plant;
#[cfg(all(test, feature = "frontier-equivariant"))]
mod relabel;
use plant::{PERIOD, SUBSTEPS, Scene, State, axes, errors};

/// Calibrated limits in latent coordinates, shared by admission and sampling.
#[must_use]
pub fn action_law(sigma: f64) -> [Axis; ACTIONS] {
    axes(sigma)
}

pub const HORIZON: u32 = 10;
pub const INPUTS: usize = 15;
pub const ACTIONS: usize = 8;
/// Native diagnostic target on disjoint development episodes. The full
/// BD-198 scorecard has a different plant and its own registered threshold.
pub const TARGET: f64 = 0.60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slopes {
    Paired,
    LeftOnly,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// Positive, strictly increasing cumulative training episode counts.
    pub schedule: Vec<u32>,
    pub episodes_per_update: u32,
    pub validation_episodes: u32,
    pub evaluation_episodes: u32,
    pub hidden: usize,
    pub cohort: Cohort,
    /// Secondary parameter-matched layouts omit both output biases.
    pub fit_output_bias: bool,
    /// Common addressed innovations across the paired arms. Exact tying
    /// always uses addressed noise. False preserves earlier dense traces.
    pub addressed_noise: bool,
    pub sigma: f64,
    pub slopes: Slopes,
    pub optimizer: Config,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            schedule: vec![16, 32, 64, 128, 256, 512],
            episodes_per_update: 16,
            validation_episodes: 16,
            evaluation_episodes: 32,
            hidden: 24,
            cohort: Cohort::FrontLidar,
            fit_output_bias: true,
            addressed_noise: false,
            sigma: 0.12,
            slopes: Slopes::Paired,
            optimizer: Config::default(),
        }
    }
}

impl Plan {
    fn validate(&self) -> Result<(), Error> {
        self.optimizer.validate()?;
        let orbit = if self.cohort == Cohort::Symmetric {
            4
        } else {
            2
        };
        if self.episodes_per_update == 0
            || !self.episodes_per_update.is_multiple_of(orbit)
            || !self.validation_episodes.is_multiple_of(orbit)
            || !self.evaluation_episodes.is_multiple_of(orbit)
            || self.episodes_per_update > 4096
            || self.schedule.is_empty()
            || self.schedule.len() > 128
            || self.validation_episodes > 4096
            || self.evaluation_episodes > 4096
            || self.schedule.last().is_some_and(|&n| n > 65_536)
            || self.schedule.windows(2).any(|p| p[0] >= p[1])
            || self
                .schedule
                .iter()
                .any(|&n| n == 0 || !n.is_multiple_of(self.episodes_per_update))
            || self.hidden == 0
            || self.hidden > 1024
            || self.evaluation_episodes == 0
            || self.validation_episodes == 0
            || !(self.sigma > 0. && self.sigma.is_finite())
        {
            return Err(Error::Invalid("invalid native velocity plan"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Split {
    Train,
    Validation,
    Test,
    Patch,
    Shift,
    /// Fixed left film, never a training friction pair. Appended because
    /// the ordinal participates in the random address of every world.
    LeftPatch,
}

/// Address a fresh development panel at each zero-based look. Preserve
/// the low word, which must be unique across the paired training seeds.
/// Unlike the look addresses, fixed validation uses the seed unchanged.
pub fn development_seed(seed: u64, look: usize) -> Result<u64, Error> {
    if look >= 128 {
        return Err(Error::Invalid(
            "development address outside registered range",
        ));
    }
    Ok(seed ^ ((look as u64 + 1) << 32))
}

#[derive(Debug, Clone, Copy)]
pub enum Control<'a> {
    Learned(&'a ActorCritic),
    Zero,
    Random(u64),
    #[cfg(feature = "frontier-equivariant")]
    EquivariantZero,
    #[cfg(feature = "frontier-equivariant")]
    EquivariantRandom(u64),
    Constant([f64; ACTIONS]),
    Nominal,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stats {
    pub environment_steps: u64,
    pub active_contacts: u64,
    pub solver_iterations: u64,
    pub max_residual: f64,
    pub slip_samples: u64,
    pub patch_contacts: u64,
    pub overloads: u64,
}
impl Stats {
    fn add(&mut self, rhs: Self) {
        self.environment_steps += rhs.environment_steps;
        self.active_contacts += rhs.active_contacts;
        self.solver_iterations += rhs.solver_iterations;
        self.max_residual = self.max_residual.max(rhs.max_residual);
        self.slip_samples += rhs.slip_samples;
        self.patch_contacts += rhs.patch_contacts;
        self.overloads += rhs.overloads;
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Episode {
    pub index: u32,
    pub world: Blake3,
    pub trajectory: Blake3,
    pub stats: Stats,
    pub return_sum: f64,
    pub normalized_error: [f64; 3],
    pub distance: Length,
    pub score: f64,
    pub crossed: bool,
    pub verdict: VerdictKind,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Evaluation {
    /// Actor calls include residual probes on the common initial views.
    pub forwards: u64,
    pub symmetry_residual: Option<f64>,
    pub split: Split,
    pub episodes: Vec<Episode>,
    pub stats: Stats,
    pub mean_score: f64,
    pub passes: u32,
    pub elapsed: Duration,
}
impl Evaluation {
    #[must_use]
    pub fn reached(&self) -> bool {
        self.mean_score >= TARGET && f64::from(self.passes) >= TARGET * self.episodes.len() as f64
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Work {
    pub original_transitions: u64,
    pub synthetic_transitions: u64,
    pub collection_forwards: u64,
    pub freeze_forwards: u64,
    pub update_forwards: u64,
    pub backwards: u64,
    pub diagnostic_forwards: u64,
    pub updates: u64,
    pub optimizer_steps: u64,
    /// One actor-plus-critic expansion at setup and after each tied step.
    pub expansions: u64,
    pub pullbacks: u64,
    pub free_parameters: usize,
    /// Environment work for the trainable policy alone.
    pub physical: Stats,
    /// Separate physical work for the fixed calibration policy. Count
    /// both this and physical for an end-to-end sampling budget.
    pub probe: Stats,
    pub probe_episodes: u64,
    pub probe_elapsed: Duration,
    /// Updates where the learned behavior distribution itself was biased.
    pub on_policy_drops: u64,
    pub failed_training_episodes: u32,
    pub setup: Duration,
    pub collection: Duration,
    pub training: Duration,
    pub snapshot: Duration,
    pub validation: Duration,
    pub validation_steps: u64,
    pub validation_forwards: u64,
    pub elapsed: Duration,
}

#[derive(Clone, Debug)]
pub struct Checkpoint {
    // Bound before held-out evaluation. Editing any public training input,
    // membership or model afterwards invalidates export.
    commitment: Blake3,
    pub episodes: u32,
    pub model: ActorCritic,
    pub model_id: Blake3,
    pub trajectory_id: Blake3,
    pub work: Work,
    pub latest: Report,
    pub validation: Evaluation,
    pub test: Evaluation,
}

#[derive(Clone, Debug)]
pub struct Run {
    pub seed: u64,
    pub tying: Tying,
    pub plan: Plan,
    pub initial_model_id: Blake3,
    pub checkpoints: Vec<Checkpoint>,
    pub train_episodes: Vec<Episode>,
    pub probe_episodes: Vec<Episode>,
    pub updates: Vec<Report>,
    pub elapsed: Duration,
}

// Validation cadence and held-out volume cannot influence this identity.
fn setup_id(seed: u64, tying: Tying, plan: &Plan, initial_model: Blake3) -> Blake3 {
    let mut out = CanonicalEncoder::new();
    out.tag(b"frob.cpu-velocity/training/1");
    out.u64(seed);
    out.str(tying.as_str());
    out.blake3(initial_model);
    out.bool(plan.slopes == Slopes::Paired);
    if plan.cohort != Cohort::FrontLidar
        || !plan.fit_output_bias
        || plan.addressed_noise
        || tying.tied()
    {
        out.tag(b"frob.cpu-velocity/cohort/1");
        out.str(plan.cohort.name());
        out.bool(plan.fit_output_bias);
        out.bool(plan.addressed_noise || tying.tied());
    }
    out.u32(plan.episodes_per_update);
    out.usize(plan.hidden);
    out.u32(HORIZON);
    out.u32(SUBSTEPS);
    out.u64(PERIOD.to_bits());
    let config = plan.optimizer;
    out.u32(config.epochs);
    vector(
        &mut out,
        &[
            plan.sigma,
            config.learning_rate,
            config.clip,
            config.value_coefficient,
            config.symmetry_coefficient,
            config.max_gradient_norm,
        ],
    );
    out.finish_digest()
}

fn encode_stats(out: &mut CanonicalEncoder, stats: Stats) {
    out.u64(stats.environment_steps);
    out.u64(stats.active_contacts);
    out.u64(stats.solver_iterations);
    out.u64(stats.max_residual.to_bits());
    out.u64(stats.slip_samples);
    out.u64(stats.patch_contacts);
    out.u64(stats.overloads);
}

fn append_calibration(chain: Blake3, probe: &Episode) -> Blake3 {
    let mut out = CanonicalEncoder::new();
    out.blake3(chain);
    out.u32(probe.index);
    out.blake3(probe.world);
    out.blake3(probe.trajectory);
    encode_stats(&mut out, probe.stats);
    out.finish_digest()
}

fn commitment(
    setup: Blake3,
    count: u32,
    model: Blake3,
    trajectory: Blake3,
    calibration: Blake3,
    stats: Stats,
) -> Blake3 {
    let mut out = CanonicalEncoder::new();
    out.tag(b"frob.cpu-velocity/checkpoint/2");
    out.blake3(setup);
    out.u32(count);
    out.blake3(model);
    out.blake3(trajectory);
    out.blake3(calibration);
    encode_stats(&mut out, stats);
    out.finish_digest()
}

impl Run {
    pub(crate) fn verified_setup(&self, checkpoint: &Checkpoint) -> Result<Blake3, Error> {
        let setup = setup_id(self.seed, self.tying, &self.plan, self.initial_model_id);
        // Calibration proves that each transformed sensor is admissible on
        // exactly this training prefix. A later checkpoint's probes and
        // all held-out records have no authority over an earlier export.
        let episodes = checkpoint.episodes as usize;
        let invalid = Error::Invalid("mismatched calibration prefix");
        let actual = self.train_episodes.get(..episodes).ok_or(invalid.clone())?;
        let probes = self.probe_episodes.get(..episodes).ok_or(invalid.clone())?;
        let mut calibration = hash_blob(b"frob.cpu-velocity/probe/1");
        for (sample, probe) in actual.iter().zip(probes) {
            if probe.index != sample.index
                || probe.world != sample.world
                || probe.stats.environment_steps != u64::from(HORIZON * SUBSTEPS)
            {
                return Err(invalid);
            }
            calibration = append_calibration(calibration, probe);
        }
        if checkpoint.work.probe_episodes != u64::from(checkpoint.episodes) {
            return Err(invalid);
        }
        if checkpoint.commitment
            != commitment(
                setup,
                checkpoint.episodes,
                checkpoint.model_id,
                checkpoint.trajectory_id,
                calibration,
                checkpoint.work.probe,
            )
        {
            return Err(Error::Invalid(
                "training setup or checkpoint changed after collection",
            ));
        }
        Ok(setup)
    }
}

pub(crate) fn append_episode(chain: Blake3, e: &Episode) -> Blake3 {
    let mut out = CanonicalEncoder::new();
    out.blake3(chain);
    out.blake3(e.world);
    out.blake3(e.trajectory);
    out.finish_digest()
}

fn vector(out: &mut CanonicalEncoder, v: &[f64]) {
    out.usize(v.len());
    for &x in v {
        out.u64(x.to_bits());
    }
}
#[must_use]
pub fn model_id(model: &ActorCritic) -> Blake3 {
    let mut out = CanonicalEncoder::new();
    out.tag(b"frob.cpu-velocity/multilayer-policy/1");
    for network in [model.actor(), model.critic()] {
        out.usize(network.in_dim);
        out.usize(network.hidden_dim);
        out.usize(network.out_dim);
        out.u64(network.action_scale.to_bits());
        out.bool(network.bounded_output);
        for p in [&network.w1, &network.b1, &network.w2, &network.b2] {
            vector(&mut out, p);
        }
    }
    out.finish_digest()
}

// Independent, reproducible addresses for setup, worlds and innovations.
// Changing the number of evaluations does not consume training randomness.
struct Stream(u64);

impl Stream {
    fn new(seed: u64, split: Split, index: u32, purpose: &[u8]) -> Self {
        let mut key = CanonicalEncoder::new();
        key.tag(b"frob.cpu-velocity/stream/1");
        key.u64(seed);
        key.i8(split as i8);
        key.u32(index);
        key.tag(purpose);
        let mut bytes = [0_u8; 8];
        bytes.copy_from_slice(&key.finish_digest().as_bytes()[..8]);
        Self(u64::from_le_bytes(bytes))
    }

    fn uniform(&mut self) -> f64 {
        // SplitMix64, retaining 52 bits in the open interval (0,1).
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (((z ^ (z >> 31)) >> 12) as f64 + 0.5) / 4_503_599_627_370_496.
    }
    fn gaussian(&mut self) -> f64 {
        let r = (-2. * self.uniform().ln()).sqrt();
        r * (std::f64::consts::TAU * self.uniform()).cos()
    }
}

fn scene(seed: u64, split: Split, index: u32, plan: &Plan) -> Scene {
    // Mirror partners have equal mass. Include both hands in training,
    // along with ordinary surfaces and symmetric transverse slopes.
    let orbit = if plan.cohort == Cohort::Symmetric {
        4
    } else {
        2
    };
    let base = index / orbit;
    let mut random = Stream::new(seed, split, base, b"world");
    let slippery = split == Split::Patch || (split == Split::Train && base.is_multiple_of(4));
    let traction = if slippery {
        [90, 960]
    } else if split == Split::Shift {
        std::array::from_fn(|_| 320 + (240. * random.uniform()) as u32)
    } else {
        std::array::from_fn(|_| 720 + (400. * random.uniform()) as u32)
    };
    let scene = Scene {
        range_mm: 2400 + (2100. * random.uniform()) as i64,
        lateral: ((2. * random.uniform() - 1.) * 100_000.) as i64,
        rate: ((2. * random.uniform() - 1.) * 250_000.) as i64,
        transverse: ((2. * random.uniform() - 1.) * 100_000.) as i64,
        phase: random.uniform() > 0.5,
        traction,
        cohort: plan.cohort,
        reverse: false,
    };
    let mut paired = if index.is_multiple_of(2) {
        scene
    } else {
        scene.mirrored()
    };
    if orbit == 4 && index & 2 != 0 {
        paired = paired.fore_aft();
    }
    if split == Split::LeftPatch {
        // Pair commands and initial conditions, but hold the film fixed
        // in world coordinates. Training includes mirrored [90, 960]
        // films and ordinary isotropic-range surfaces, never this law.
        paired.traction = [45, 850];
    }
    if plan.slopes == Slopes::LeftOnly {
        paired.transverse = paired.transverse.abs().max(1);
    }
    paired
}

fn network(seed: u64, hidden: usize, zero: bool) -> Result<ActorCritic, Error> {
    let mut random = Stream::new(seed, Split::Train, 0, b"initial weights");
    let mut mlp = |outputs: usize| -> Result<MlpPolicy, Error> {
        let mut weights = |n: usize, scale: f64| -> Vec<f64> {
            if zero {
                vec![0.; n]
            } else {
                (0..n).map(|_| random.gaussian() * scale).collect()
            }
        };
        Ok(MlpPolicy::new(
            INPUTS,
            hidden,
            outputs,
            weights(hidden * INPUTS, 0.5 / (INPUTS as f64).sqrt()),
            vec![0.; hidden],
            weights(hidden * outputs, 0.04 / (hidden as f64).sqrt()),
            vec![0.; outputs],
            1.,
            false,
        )?)
    };
    ActorCritic::new(mlp(ACTIONS)?, mlp(1)?)
}

fn world_id(scene: Scene) -> Blake3 {
    let mut out = CanonicalEncoder::new();
    out.tag(b"frob.cpu-velocity/world/1");
    for x in [scene.range_mm, scene.lateral, scene.rate, scene.transverse] {
        out.i128(i128::from(x));
    }
    for x in scene.traction {
        out.u32(x);
    }
    out.bool(scene.phase);
    out.bool(scene.cohort != Cohort::Symmetric);
    if scene.cohort != Cohort::FrontLidar {
        out.str(scene.cohort.name());
        out.bool(scene.reverse);
    }
    out.finish_digest()
}

/// Rollouts of the fixed, equivariant kinematic controller in exactly
/// the same training worlds as the corresponding PPO batch. Independent
/// plant states are advanced at every tick, including the mirror partners.
/// No synthetic observations or policy gradients enter this measurement.
pub(super) struct Probe {
    first: u32,
    observations: Vec<Vec<f64>>,
}

impl Probe {
    pub(super) fn confirm(
        &self,
        declared: &Admission,
        originals: &[Sample],
    ) -> Result<Admission, Error> {
        if self.observations.len() != originals.len()
            || !originals.len().is_multiple_of(HORIZON as usize)
        {
            return Err(Error::Invalid("incomplete training-world probe"));
        }
        let mut measured = Vec::with_capacity(originals.len());
        for (i, (obs, sample)) in self.observations.iter().zip(originals).enumerate() {
            let start = i.is_multiple_of(HORIZON as usize);
            let done = (i + 1).is_multiple_of(HORIZON as usize);
            let tick = u64::from(self.first) * u64::from(HORIZON) + i as u64;
            if sample.transition.tick != tick
                || sample.transition.done != done
                || (start && sample.transition.obs != *obs)
            {
                return Err(Error::Invalid("probe differs from training world or tick"));
            }
            measured.push(Measurement {
                obs,
                done,
                weight: sample.weight,
            });
        }
        declared.confirm_probe(&measured)
    }
}

enum Policy<'a> {
    Sample {
        model: &'a ActorCritic,
        random: Stream,
        address: Option<WorldAddr>,
        store: &'a mut Vec<Sample>,
    },
    Mean(&'a ActorCritic),
    Constant([f64; ACTIONS]),
    Nominal,
    Probe(&'a mut Probe),
}

fn play(
    s: Scene,
    index: u32,
    admission: &Admission,
    mut policy: Policy<'_>,
) -> Result<Episode, Error> {
    let mut state = State::default();
    let mut trace = CanonicalEncoder::new();
    let world = world_id(s);
    trace.tag(b"frob.cpu-velocity/path/1");
    trace.blake3(world);
    let mut stats = Stats::default();
    let mut return_sum = 0.;
    let mut rates = [0.; 3];
    let mut obs = state.observe(s);
    for t in 0..HORIZON {
        let (limited, behavior) = match &mut policy {
            Policy::Sample {
                model,
                random,
                address,
                ..
            } => {
                let mut noise = [0.; ACTIONS];
                if let Some(world) = address {
                    crate::policy::innovations(*world, u64::from(t), &mut noise)?;
                } else {
                    noise = std::array::from_fn(|_| random.gaussian());
                }
                let draw = model.draw(admission, &obs, &noise)?;
                (draw.limited, Some((draw.latent, draw.log_prob, draw.value)))
            }
            Policy::Mean(model) => (admission.clipped(&model.actor().forward(&obs)?)?, None),
            Policy::Constant(a) => (admission.clipped(a)?, None),
            Policy::Nominal => (admission.clipped(&state.nominal(s))?, None),
            Policy::Probe(probe) => {
                probe.observations.push(obs.clone());
                (admission.clipped(&state.nominal(s))?, None)
            }
        };
        let step = state.step(s, &limited, 64)?;
        let next = state.observe(s);
        stats.add(step.stats);
        return_sum += step.reward;
        if t >= 2 {
            for (sum, v) in rates.iter_mut().zip(step.rates) {
                *sum += v / f64::from(HORIZON - 2);
            }
        }
        vector(&mut trace, &obs);
        vector(&mut trace, &limited);
        vector(&mut trace, &step.rates);
        trace.u64(step.reward.to_bits());
        trace.u64(step.stats.environment_steps);
        trace.u64(step.stats.slip_samples);
        trace.u64(step.stats.overloads);
        trace.u64(step.stats.patch_contacts);
        trace.u64(step.stats.solver_iterations);
        trace.u64(step.stats.max_residual.to_bits());
        if let (Policy::Sample { store, .. }, Some((latent, log_prob, value))) =
            (&mut policy, behavior)
        {
            vector(&mut trace, &latent);
            trace.u64(log_prob.to_bits());
            trace.u64(value.to_bits());
            let tracked = errors(step.rates, s.goal()).iter().all(|x| x.abs() <= 1.);
            let transition = Transition {
                tick: u64::from(index) * u64::from(HORIZON) + u64::from(t),
                obs,
                action: latent,
                reward: step.reward,
                value_estimate: value,
                done: t + 1 == HORIZON,
                task_verdict: if tracked {
                    VerdictKind::Pass
                } else {
                    VerdictKind::Fail
                },
            };
            store.push(Sample {
                transition,
                next_obs: next.clone(),
                log_prob,
                dt_sim: Time::new(PERIOD),
                environment_steps: SUBSTEPS,
                weight: 1.,
                advantage: 0.,
                value_target: 0.,
            });
        }
        obs = next;
    }
    vector(&mut trace, &obs);
    vector(&mut trace, &state.displacement());
    let normalized_error = errors(rates, s.goal());
    let score = (-0.5 * normalized_error.iter().map(|x| x * x).sum::<f64>() / 3.).exp();
    let distance_m = s.progress(state.displacement()[0]);
    let crossed = distance_m >= 0.25 && stats.patch_contacts > 0;
    let pass = normalized_error.iter().all(|x| x.abs() <= 1.)
        && stats.overloads == 0
        && distance_m >= 0.25;
    Ok(Episode {
        index,
        world,
        trajectory: trace.finish_digest(),
        stats,
        return_sum,
        normalized_error,
        score,
        distance: Length::new(distance_m),
        crossed,
        verdict: if pass {
            VerdictKind::Pass
        } else {
            VerdictKind::Fail
        },
    })
}

fn admission(
    seed: u64,
    split: Split,
    offset: u32,
    count: u32,
    plan: &Plan,
    tying: Tying,
) -> Result<Admission, Error> {
    let worlds = (offset..offset + count)
        .map(|index| scene(seed, split, index, plan).atom())
        .collect::<Vec<_>>();
    Admission::declare(
        &observations(plan.cohort)?,
        &worlds,
        &axes(plan.sigma),
        tying,
    )
}

/// Check the actual first training law, without constructing a network,
/// stepping the plant or claiming the empirical check has passed.
pub fn preview(seed: u64, tying: Tying, plan: &Plan) -> Result<Admission, Error> {
    plan.validate()?;
    admission(seed, Split::Train, 0, plan.episodes_per_update, plan, tying)
}

/// Count independent learned coordinates for both networks. The training
/// profile has a fixed sigma. It is never a fitted per-channel weight.
pub fn parameter_count(tying: Tying, plan: &Plan) -> Result<usize, Error> {
    let admission = preview(0, tying, plan)?;
    #[cfg(feature = "frontier-equivariant")]
    if tying == Tying::Equivariant {
        return Ok(shape(
            &admission.obs,
            &admission.axes,
            plan.hidden,
            plan.fit_output_bias,
        )?
        .manifest()
        .free_parameters);
    }
    let input = admission.obs.key().sensors.len();
    let output = admission.axes.len() + 1;
    Ok((2 * (input + 1) + output) * plan.hidden + usize::from(plan.fit_output_bias) * output)
}

/// Secondary exact comparison. With the two output biases disabled the
/// expanded hidden width is the only free dimension left to match.
#[cfg(feature = "frontier-equivariant")]
pub fn matched_width(ordinary: &Plan) -> Result<usize, Error> {
    if ordinary.fit_output_bias {
        return Err(Error::Invalid(
            "equal-parameter comparison requires omitted output biases",
        ));
    }
    let n = parameter_count(Tying::None, ordinary)?;
    let order = observations(ordinary.cohort)?.elements().elements().len();
    let tied = Plan {
        hidden: ordinary.hidden * order,
        ..ordinary.clone()
    };
    if parameter_count(Tying::Equivariant, &tied)? != n {
        return Err(Error::Invalid("no exact parameter match"));
    }
    Ok(tied.hidden)
}

/// Evaluate a frozen mean or one of the independent negative controls.
/// No stream advances any training or optimizer state.
pub fn evaluate(
    seed: u64,
    split: Split,
    program: Control<'_>,
    plan: &Plan,
) -> Result<Evaluation, Error> {
    let start = Instant::now();
    plan.validate()?;
    let count = if split == Split::Validation {
        plan.validation_episodes
    } else {
        plan.evaluation_episodes
    };
    let permit = admission(seed, split, 0, count, plan, Tying::None)?;
    let initialized;
    let control = match program {
        #[cfg(feature = "frontier-equivariant")]
        Control::EquivariantZero | Control::EquivariantRandom(_) => {
            let (key, zero) = match program {
                Control::EquivariantRandom(n) => (n, false),
                _ => (0, true),
            };
            let model = network(key, plan.hidden, zero)?;
            initialized =
                Coordinates::new(&permit.obs, &permit.axes, &model, plan.fit_output_bias)?
                    .model()?;
            Control::Learned(&initialized)
        }
        Control::Zero | Control::Random(_) => {
            let (key, zero) = match program {
                Control::Random(n) => (n, false),
                _ => (0, true),
            };
            initialized = network(key, plan.hidden, zero)?;
            Control::Learned(&initialized)
        }
        other => other,
    };
    let mut episodes = Vec::with_capacity(count as usize);
    let mut starts = Vec::with_capacity(count as usize);
    let mut passes = 0;
    let mut stats = Stats::default();
    let mut total = 0.;
    let mut forwards = 0;
    for index in 0..count {
        let s = scene(seed, split, index, plan);
        let policy = match control {
            Control::Learned(model) => {
                starts.push(State::default().observe(s));
                forwards += u64::from(HORIZON);
                Policy::Mean(model)
            }
            Control::Constant(a) => Policy::Constant(a),
            Control::Nominal => Policy::Nominal,
            _ => return Err(Error::Invalid("unresolved evaluation control")),
        };
        let episode = play(s, index, &permit, policy)?;
        total += episode.score;
        passes += u32::from(episode.verdict.is_pass());
        stats.add(episode.stats);
        episodes.push(episode);
    }
    let symmetry_residual = if let Control::Learned(model) = control {
        let measured = model.residual(&permit, &starts)?;
        if measured.is_some() {
            forwards += u64::from(count) * permit.elements().len() as u64;
        }
        measured
    } else {
        None
    };
    Ok(Evaluation {
        split,
        episodes,
        stats,
        mean_score: total / f64::from(count),
        passes,
        symmetry_residual,
        forwards,
        elapsed: start.elapsed(),
    })
}

// Exactly one GAE pass over actual trajectories. An augmented copy
// neither triggers a new simulation nor creates a second advantage.
fn targets(samples: &mut [Sample]) -> Result<(), Error> {
    let mut buffer = RolloutBuffer::with_capacity(samples.len());
    for s in samples.iter() {
        buffer.push(s.transition.clone());
    }
    let gae = compute_gae(
        &buffer,
        GaeConfig {
            gamma: (-0.5025 * PERIOD).exp(),
            lambda: (-2.565 * PERIOD).exp(),
            bootstrap_value: 0.,
        },
    )
    .map_err(|_| Error::Invalid("invalid original rollout for GAE"))?;
    for ((s, a), v) in samples.iter_mut().zip(gae.advantages).zip(gae.returns) {
        s.advantage = a;
        s.value_target = v;
    }
    Ok(())
}

/// Train on fixed prefixes. Both arms use the same random addresses,
/// drive limits, validation cadence and optimizer. A failed contact
/// solve returns its tick, foot and residual without imputing an episode.
pub fn run(seed: u64, tying: Tying, plan: &Plan) -> Result<Run, Error> {
    train(seed, tying, plan, Mode::Native)
}

#[derive(Clone, Copy)]
enum Mode {
    Native,
    #[cfg(feature = "diagnostic-overrides")]
    Diagnostic,
}

fn optimizer(seed: u64, tying: Tying, plan: &Plan, _mode: Mode) -> Result<Trainer, Error> {
    let initial = network(seed, plan.hidden, false)?;
    #[cfg(feature = "frontier-equivariant")]
    if tying == Tying::Equivariant {
        let declaration = preview(seed, tying, plan)?;
        let (group, axes) = (&declaration.obs, &declaration.axes);
        let coords = match _mode {
            Mode::Native => Coordinates::new(group, axes, &initial, plan.fit_output_bias)?,
            #[cfg(feature = "diagnostic-overrides")]
            Mode::Diagnostic => Coordinates::diagnostic(
                group,
                &observations(Cohort::Symmetric)?,
                axes,
                &initial,
                plan.fit_output_bias,
            )?,
        };
        return Trainer::tied(coords);
    }
    if tying.tied() {
        return Err(Error::Invalid("unsupported tied optimizer"));
    }
    Ok(Trainer::dense(initial, plan.fit_output_bias))
}

fn train(seed: u64, tying: Tying, plan: &Plan, mode: Mode) -> Result<Run, Error> {
    let started = Instant::now();
    plan.validate()?;
    let mut trainer = optimizer(seed, tying, plan, mode)?;
    let initial_model_id = model_id(trainer.model());
    let setup = setup_id(seed, tying, plan, initial_model_id);
    let mut trajectory_id = hash_blob(b"frob.cpu-velocity/prefix/1");
    let mut calibration = hash_blob(b"frob.cpu-velocity/probe/1");
    let mut work = Work {
        expansions: u64::from(tying.tied()),
        free_parameters: trainer.parameters(),
        setup: started.elapsed(),
        ..Work::default()
    };
    let mut frozen = Vec::new();
    let mut train_episodes = Vec::new();
    let mut probe_episodes = Vec::new();
    let mut updates = Vec::new();
    let mut offset = 0;
    for &episodes in &plan.schedule {
        while offset < episodes {
            let start = Instant::now();
            let permit = admission(
                seed,
                Split::Train,
                offset,
                plan.episodes_per_update,
                plan,
                tying,
            )?;
            let mut samples = Vec::with_capacity((plan.episodes_per_update * HORIZON) as usize);
            work.collection += start.elapsed();
            let start = Instant::now();
            let mut probe = Probe {
                first: offset,
                observations: Vec::with_capacity(samples.capacity()),
            };
            for index in offset..offset + plan.episodes_per_update {
                let episode = play(
                    scene(seed, Split::Train, index, plan),
                    index,
                    &permit,
                    Policy::Probe(&mut probe),
                )?;
                work.probe.add(episode.stats);
                work.probe_episodes += 1;
                calibration = append_calibration(calibration, &episode);
                probe_episodes.push(episode);
            }
            work.probe_elapsed += start.elapsed();
            let start = Instant::now();
            for index in offset..offset + plan.episodes_per_update {
                let policy = Policy::Sample {
                    model: trainer.model(),
                    random: Stream::new(seed, Split::Train, index, b"latent innovations"),
                    address: (plan.addressed_noise || tying.tied())
                        .then(|| WorldAddr::recorded(seed, index, 0)),
                    store: &mut samples,
                };
                let episode = play(
                    scene(seed, Split::Train, index, plan),
                    index,
                    &permit,
                    policy,
                )?;
                work.physical.add(episode.stats);
                work.failed_training_episodes += u32::from(!episode.verdict.is_pass());
                trajectory_id = append_episode(trajectory_id, &episode);
                train_episodes.push(episode);
            }
            work.collection += start.elapsed();
            let start = Instant::now();
            targets(&mut samples)?;
            let report = trainer.update_with_probe(&permit, &samples, plan.optimizer, &probe)?;
            work.training += start.elapsed();
            work.on_policy_drops += u64::from(!report.behavior_dropped.is_empty());
            work.updates += 1;
            work.optimizer_steps += u64::from(report.cost.epochs);
            if tying.tied() {
                work.expansions += u64::from(report.cost.epochs);
                work.pullbacks += u64::from(report.cost.epochs);
            }
            work.original_transitions += report.cost.original_transitions;
            work.synthetic_transitions += report.cost.synthetic_transitions;
            work.collection_forwards += 2 * report.cost.original_transitions;
            work.freeze_forwards += report.cost.freeze_forwards;
            work.update_forwards += report.cost.update_forwards;
            work.backwards += report.cost.backwards;
            work.diagnostic_forwards += report.cost.diagnostic_forwards;
            updates.push(report);
            offset += plan.episodes_per_update;
        }
        let start = Instant::now();
        let model = trainer.model().clone();
        let digest = model_id(&model);
        let committed = commitment(
            setup,
            episodes,
            digest,
            trajectory_id,
            calibration,
            work.probe,
        );
        let latest = updates
            .last()
            .ok_or(Error::Invalid("missing optimizer update"))?
            .clone();
        work.snapshot += start.elapsed();
        let validation = evaluate(seed, Split::Validation, Control::Learned(&model), plan)?;
        work.validation += validation.elapsed;
        work.validation_steps += validation.stats.environment_steps;
        work.validation_forwards += validation.forwards;
        work.elapsed = started.elapsed();
        frozen.push((
            committed,
            episodes,
            model,
            digest,
            trajectory_id,
            work,
            latest,
            validation,
        ));
    }
    let mut checkpoints = Vec::with_capacity(frozen.len());
    for (committed, episodes, model, model_id, trajectory_id, work, latest, validation) in frozen {
        let test = evaluate(seed, Split::Test, Control::Learned(&model), plan)?;
        checkpoints.push(Checkpoint {
            commitment: committed,
            episodes,
            model,
            model_id,
            trajectory_id,
            work,
            latest,
            validation,
            test,
        });
    }
    Ok(Run {
        seed,
        tying,
        plan: plan.clone(),
        initial_model_id,
        checkpoints,
        train_episodes,
        probe_episodes,
        updates,
        elapsed: started.elapsed(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::augmentation::{Batch, DropReason, Trivial};
    use frob_algebra::group::context::{Breaker, Frame};

    fn hand() -> Scene {
        Scene {
            range_mm: 3000,
            lateral: 42_000,
            rate: -130_000,
            transverse: 55_000,
            traction: [90, 960],
            phase: true,
            cohort: Cohort::FrontLidar,
            reverse: false,
        }
    }
    fn permitted(s: Scene) -> Admission {
        Admission::declare(
            &observations(s.cohort).unwrap(),
            &[s.atom(), s.mirrored().atom()],
            &axes(0.12),
            Tying::Augmentation,
        )
        .unwrap()
    }
    fn error(a: &[f64], b: &[f64]) -> f64 {
        assert_eq!(a.len(), b.len());
        a.iter()
            .zip(b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0, f64::max)
    }

    #[test]
    fn left_patch_stays_left_across_commands_and_breaks_the_task_mirror() {
        for cohort in [Cohort::Symmetric, Cohort::FrontLidar] {
            let plan = Plan {
                cohort,
                ..Plan::default()
            };
            for index in 0..32 {
                let s = scene(53, Split::LeftPatch, index, &plan);
                assert_eq!(s.traction, [45, 850]);
                assert!(
                    scene(53, Split::Train, index, &plan)
                        .traction
                        .iter()
                        .all(|&t| t >= 90)
                );
                assert_ne!(world_id(s), world_id(scene(53, Split::Patch, index, &plan)));
            }
            let panel = admission(53, Split::LeftPatch, 0, 16, &plan, Tying::None).unwrap();
            assert!(!panel.elements().contains(&1));
            assert!(
                panel
                    .dropped()
                    .iter()
                    .any(|d| d.element == 1 && d.reason == DropReason::WorldLaw)
            );
            assert!(
                preview(53, Tying::Augmentation, &plan)
                    .unwrap()
                    .elements()
                    .contains(&1)
            );
            let measured = evaluate(53, Split::LeftPatch, Control::Nominal, &plan).unwrap();
            assert!(measured.episodes.iter().all(|e| e.stats.patch_contacts > 0));
        }
    }

    #[test]
    fn development_addresses_partition_looks_seeds_and_validation() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in [0, 1, (1 << 52) + 17, u64::MAX] {
            assert!(seen.insert(seed));
            for look in 0..128 {
                let address = development_seed(seed, look).unwrap();
                assert!(seen.insert(address));
                assert_eq!(address as u32, seed as u32);
            }
        }
        assert!(development_seed(1, 128).is_err());
    }

    #[test]
    fn gamma_aug_excludes_fore_aft_with_front_lidar() {
        assert_eq!(
            observations(Cohort::Symmetric)
                .unwrap()
                .elements()
                .elements(),
            [0, 1, 2, 3]
        );
        let group = observations(Cohort::FrontLidar).unwrap();
        assert_eq!(group.elements().elements(), [0, 1]);
        let a = permitted(hand());
        assert_eq!(a.elements(), [0, 1]);
        assert!(
            a.dropped().iter().any(
                |d| d.element == 2 && d.reason == DropReason::Observation(Breaker::Calibration)
            )
        );
        assert_eq!(a.latent(2, &[0.; 8]), Err(Error::OutsideGroup(2)));
    }

    #[test]
    fn gamma_aug_admits_mirror_with_symmetric_slopes() {
        let s = hand();
        let a = permitted(s);
        assert_eq!(a.elements(), [0, 1]);
        let frame = Frame::new(
            observations(Cohort::FrontLidar)
                .unwrap()
                .elements()
                .parent(),
            1,
        )
        .unwrap();
        assert!(!frame.fixes_direction(s.atom().gravity));
        assert!(!frame.fixes(&s.atom().patch));
        assert_eq!(
            frame.grid_vector(s.atom().gravity, false),
            Some(s.mirrored().atom().gravity)
        );
    }

    #[test]
    fn gamma_aug_refuses_one_sided_slopes() {
        let s = hand();
        let mut wrong = s.mirrored();
        wrong.transverse = s.transverse;
        let group = observations(Cohort::FrontLidar).unwrap();
        let refused = |worlds: &[_]| {
            let err =
                Admission::declare(&group, worlds, &axes(0.12), Tying::Augmentation).unwrap_err();
            let Error::Trivial(report) = err else {
                panic!("wrong refusal {err}")
            };
            assert!(
                report
                    .elements_dropped
                    .iter()
                    .any(|d| d.element == 1 && d.reason == DropReason::WorldLaw)
            );
        };
        refused(&[s.atom(), wrong.atom()]);
        let mut overweight = s.mirrored().atom();
        overweight.multiplicity = 2;
        refused(&[s.atom(), overweight]);
        let mut wrong_command = s.mirrored().atom();
        wrong_command.command = s.atom().command;
        refused(&[s.atom(), wrong_command]);
        // Each marginal is symmetric. A joint mirror toggles all three
        // bits, sending this even-parity support to a disjoint odd one.
        let atoms = [s.atom(), s.mirrored().atom()];
        let even = [(0, 0, 0), (1, 0, 1), (1, 1, 0), (0, 1, 1)].map(|(terrain, command, phase)| {
            super::super::World {
                command: atoms[command].command,
                support: atoms[phase].support.clone(),
                ..atoms[terrain].clone()
            }
        });
        refused(&even);
        assert_eq!(Trivial::EXIT, 3);
        assert_eq!(Trivial::SLUG, "tying-group-trivial");
        assert_eq!(Trivial::POINTER, "tying");
        assert_eq!(Trivial::OBSERVED, "aug order 1");
        assert!(Trivial::REPAIRS[0].contains("--tying none"));
        assert!(Trivial::REPAIRS[1].contains("frob analyze symmetry"));
        let baseline = Admission::declare(&group, &[s.atom()], &axes(0.12), Tying::None).unwrap();
        assert_eq!(baseline.elements(), [0]);
    }

    #[test]
    fn sagittal_mirror_parity_pitch_keeps_sign() {
        let a = permitted(hand());
        let motors = a.latent(1, &[1., 2., 3., 4., 5., 6., 7., 8.]).unwrap();
        assert_eq!(motors, [3., -4., 1., -2., 7., -8., 5., -6.]);
        let mut channels = [0.; INPUTS];
        channels[0] = 1.;
        channels[1] = 2.;
        channels[2] = 3.;
        channels[5] = 4.;
        let mirrored = a.observation(1, &channels).unwrap();
        assert_eq!(&mirrored[..3], &[1., -2., -3.]);
        assert_eq!(mirrored[5], -4.);
    }

    fn transformed_error(mutant: Option<f64>, bias: f64) -> (f64, f64) {
        let s = hand();
        let permit = permitted(s);
        let (mut left, mut right) = (State::default(), State::default());
        let mut worst = 0.0_f64;
        let mut reward = 0.0_f64;
        for tick in 0..HORIZON {
            let latent = [1.57, 0.16, 0.8, -0.14, 0.43, 0.25, 0.28, -0.20];
            let mut image = permit.latent(1, &latent).unwrap();
            if let Some(sign) = mutant {
                let (feet, rest) = image.as_chunks_mut::<2>();
                assert!(rest.is_empty());
                assert_eq!(feet.len(), 4);
                for (dst, src) in feet.iter_mut().zip([1, 0, 3, 2]) {
                    dst[0] = sign * latent[2 * src];
                    dst[1] = sign * latent[2 * src + 1];
                }
            }
            let a = left.step(s, &permit.clipped(&latent).unwrap(), 64).unwrap();
            let b = right
                .step(s.mirrored(), &permit.clipped(&image).unwrap(), 64)
                .unwrap();
            assert_eq!(a.stats.environment_steps, u64::from(SUBSTEPS));
            assert_eq!(a.stats.active_contacts, 2 * u64::from(SUBSTEPS));
            assert_eq!(left.tick, tick + 1);
            let transformed = permit.observation(1, &left.observe(s)).unwrap();
            let actual = right.observe(s.mirrored());
            worst = worst.max(error(&transformed, &actual));
            reward =
                reward.max(((a.reward + bias * a.rates[1]) - (b.reward + bias * b.rates[1])).abs());
        }
        (worst, reward)
    }

    #[test]
    fn augment_transition_is_real_transition_of_mirrored_world() {
        let (next, reward) = transformed_error(None, 0.);
        assert!(
            next < 1e-11 && reward < 1e-11,
            "next {next}, reward {reward}"
        );
        assert!(transformed_error(None, 1.).1 > 1e-3);
    }

    #[test]
    fn four_task_images_transport_contact_phase_clipping_and_signed_progress() {
        let s = Scene {
            cohort: Cohort::Symmetric,
            ..hand()
        };
        let orbit = [s, s.mirrored(), s.fore_aft(), s.fore_aft().mirrored()];
        let permit = Admission::declare(
            &observations(s.cohort).unwrap(),
            &orbit.map(Scene::atom),
            &axes(0.12),
            Tying::Augmentation,
        )
        .unwrap();
        assert_eq!(permit.elements(), [0, 1, 2, 3]);
        let latent = [1.57, 0.16, 0.8, -0.14, 0.43, 0.25, 0.28, -0.20];
        let action = permit.clipped(&latent).unwrap();
        assert!(action[0] < latent[0]);
        for (g, image) in orbit.into_iter().enumerate() {
            let mut left = State::default();
            let mut right = State::default();
            let transported = permit.clipped(&permit.latent(g, &latent).unwrap()).unwrap();
            assert_eq!(transported, permit.latent(g, &action).unwrap());
            for tick in 0..HORIZON {
                let a = left.step(s, &action, 64).unwrap();
                let b = right.step(image, &transported, 64).unwrap();
                assert_eq!(a.stats.active_contacts, b.stats.active_contacts);
                let expected = permit.observation(g, &left.observe(s)).unwrap();
                let actual = right.observe(image);
                assert!(
                    error(&expected, &actual) < 1e-11,
                    "g={g} tick={tick} {expected:?} {actual:?}"
                );
                assert!((a.reward - b.reward).abs() < 1e-11);
                assert!(
                    (s.progress(left.displacement()[0]) - image.progress(right.displacement()[0]))
                        .abs()
                        < 1e-11
                );
            }
            assert!(left.displacement()[0].abs() > 1e-3);
        }
    }

    #[test]
    fn wrong_parity_tables_detected() {
        for sign in [1., -1.] {
            assert!(transformed_error(Some(sign), 0.).0 > 1e-2);
        }
    }

    #[test]
    fn unverified_contact_never_commits_partial_state() {
        let mut state = State::default();
        let before = state.observe(hand());
        assert!(matches!(
            state.step(hand(), &[1.; ACTIONS], 1),
            Err(Error::Contact { .. })
        ));
        assert_eq!(state.tick, 0);
        assert_eq!(state.displacement(), [0.; 2]);
        assert_eq!(state.observe(hand()), before);
    }

    #[test]
    fn independent_world_probe_rejects_a_dynamic_sensor_bias_and_wrong_prefix() {
        let s = hand();
        let permit = permitted(s);
        let model = network(5, 8, false).unwrap();
        let mut probe = Probe {
            first: 0,
            observations: Vec::new(),
        };
        let mut original = Vec::new();
        for (i, world) in [s, s.mirrored()].into_iter().enumerate() {
            let index = i as u32;
            let calibration = play(world, index, &permit, Policy::Probe(&mut probe)).unwrap();
            let behavior = play(
                world,
                index,
                &permit,
                Policy::Sample {
                    model: &model,
                    random: Stream::new(5, Split::Train, index, b"draw"),
                    address: None,
                    store: &mut original,
                },
            )
            .unwrap();
            assert_eq!(calibration.world, behavior.world);
            assert_ne!(calibration.trajectory, behavior.trajectory);
        }
        assert_eq!(
            probe.confirm(&permit, &original).unwrap().elements(),
            [0, 1]
        );
        probe.first = 2;
        assert!(matches!(
            probe.confirm(&permit, &original),
            Err(Error::Invalid(_))
        ));
        probe.first = 0;
        for (i, obs) in probe.observations.iter_mut().enumerate() {
            if !i.is_multiple_of(HORIZON as usize) {
                obs[4] = 1.;
            }
        }
        let mut trainer = Trainer::new(model);
        let before = trainer.clone();
        let Err(Error::Trivial(r)) =
            trainer.update_with_probe(&permit, &original, Config::default(), &probe)
        else {
            panic!("biased dynamic observations must reject the probe");
        };
        assert!(r.elements_dropped.iter().any(|d| d.reason
            == DropReason::Statistics {
                channel: 4,
                moment: 1
            }));
        assert_eq!(trainer, before);
    }

    #[test]
    fn physical_rollout_includes_latent_images_and_preserves_terminal_masks() {
        let fixture = hand();
        let permit = permitted(fixture);
        let model = network(5, 8, false).unwrap();
        let mut original = Vec::new();
        for (i, world) in [fixture, fixture.mirrored()].into_iter().enumerate() {
            play(
                world,
                i as u32,
                &permit,
                Policy::Sample {
                    model: &model,
                    random: Stream::new(5, Split::Train, i as u32, b"draw"),
                    address: None,
                    store: &mut original,
                },
            )
            .unwrap();
        }
        targets(&mut original).unwrap();
        let batch = Batch::freeze(&model, &permit, &original).unwrap();
        assert_eq!(batch.images().len(), 4 * HORIZON as usize);
        let (pairs, rest) = batch.images().as_chunks::<2>();
        assert!(rest.is_empty());
        for [original, image] in pairs {
            assert_eq!((original.element, image.element), (0, 1));
            assert_eq!(original.original, image.original);
            let (a, b) = (&original.sample, &image.sample);
            assert_eq!(a.transition.reward, b.transition.reward);
            assert_eq!(a.transition.done, b.transition.done);
            assert_eq!(a.transition.task_verdict, b.transition.task_verdict);
            assert_eq!(a.advantage, b.advantage);
            assert_eq!(a.value_target, b.value_target);
            assert_eq!(a.dt_sim, b.dt_sim);
            assert_eq!(a.weight, b.weight);
            assert_eq!(permit.observation(1, &a.next_obs).unwrap(), b.next_obs);
        }
    }
}
