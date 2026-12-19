//! Full-minibatch CPU PPO with a diagonal latent Gaussian and a separate
//! scalar value MLP. All probabilities are log densities in natural units.
use super::{Admission, Axis, Dropped, Error, Image, MlpPolicy, Sample, Time, Tying};
#[cfg(feature = "frontier-equivariant")]
use crate::policy::equivariant::velocity::Coordinates;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub struct ActorCritic {
    actor: MlpPolicy,
    critic: MlpPolicy,
}

/// MLP fields are public. Revalidate shape and weights once on entry.
fn checked(net: MlpPolicy) -> Result<MlpPolicy, Error> {
    if net.in_dim == 0 || net.out_dim == 0 || net.hidden_dim == 0 || net.action_scale <= 0. {
        return Err(Error::Invalid("empty or nonpositive network scale"));
    }
    Ok(MlpPolicy::new(
        net.in_dim,
        net.hidden_dim,
        net.out_dim,
        net.w1,
        net.b1,
        net.w2,
        net.b2,
        net.action_scale,
        net.bounded_output,
    )?)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Draw {
    pub latent: Vec<f64>,
    pub limited: Vec<f64>,
    pub log_prob: f64,
    pub value: f64,
}

struct Evaluation {
    actor_hidden: Vec<f64>,
    critic_hidden: Vec<f64>,
    mean: Vec<f64>,
    value: f64,
}

fn finite(value: f64) -> Result<f64, Error> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(Error::Invalid("nonfinite PPO arithmetic"))
    }
}

fn density(mean: &[f64], axes: &[Axis], latent: &[f64]) -> Result<f64, Error> {
    if latent.len() != mean.len() || axes.len() != mean.len() {
        return Err(Error::Invalid("action and latent law dimensions differ"));
    }
    let mut sum = 0.;
    for ((&a, &mu), axis) in latent.iter().zip(mean).zip(axes) {
        let z = (a - mu) / axis.sigma;
        sum -= 0.5 * (z * z + std::f64::consts::TAU.ln()) + axis.sigma.ln();
    }
    finite(sum)
}

impl ActorCritic {
    pub fn new(actor: MlpPolicy, critic: MlpPolicy) -> Result<Self, Error> {
        if actor.in_dim != critic.in_dim || critic.out_dim != 1 {
            return Err(Error::Invalid(
                "critic must evaluate one scalar on actor observations",
            ));
        }
        Ok(Self {
            actor: checked(actor)?,
            critic: checked(critic)?,
        })
    }
    #[must_use]
    pub const fn actor(&self) -> &MlpPolicy {
        &self.actor
    }
    #[must_use]
    pub const fn critic(&self) -> &MlpPolicy {
        &self.critic
    }

    fn evaluate(&self, obs: &[f64]) -> Result<Evaluation, Error> {
        let (actor_hidden, mean) = self.actor.forward_cached(obs)?;
        let (critic_hidden, value) = self.critic.forward_cached(obs)?;
        Ok(Evaluation {
            actor_hidden,
            mean,
            critic_hidden,
            value: value[0],
        })
    }

    /// Draw from caller-supplied independent standard Gaussian innovations.
    /// Common innovations permit reproducible paired experiments. The
    /// simulator consumes `limited` and the rollout stores `latent`.
    pub fn draw(&self, admission: &Admission, obs: &[f64], noise: &[f64]) -> Result<Draw, Error> {
        if noise.len() != admission.axes.len()
            || noise.len() != self.actor.out_dim
            || obs.len() != admission.obs.key().sensors.len()
        {
            return Err(Error::Invalid(
                "invalid observation or innovation dimensions",
            ));
        }
        let e = self.evaluate(obs)?;
        let latent: Vec<_> = noise
            .iter()
            .zip(&e.mean)
            .zip(&admission.axes)
            .map(|((&z, &mu), axis)| mu + z * axis.sigma)
            .collect();
        let log_prob = density(&e.mean, &admission.axes, &latent)?;
        Ok(Draw {
            limited: admission.clipped(&latent)?,
            latent,
            log_prob,
            value: e.value,
        })
    }

    fn validate(&self, admission: &Admission, rows: usize) -> Result<(), Error> {
        if self.actor.in_dim != admission.obs.key().sensors.len()
            || self.actor.out_dim != admission.axes.len()
        {
            return Err(Error::Invalid(
                "policy dimensions disagree with the admitted action",
            ));
        }
        // Include transformed pairs, hidden activations, cotangents and
        // the row headers. Refuse excessive temporary storage up front.
        let words = self
            .actor
            .in_dim
            .saturating_mul(2)
            .saturating_add(self.actor.out_dim.saturating_mul(3))
            .saturating_add(self.actor.hidden_dim)
            .saturating_add(self.critic.hidden_dim)
            .saturating_add(64);
        if rows.saturating_mul(words) > 8 * 1024 * 1024 {
            return Err(Error::Invalid(
                "split the PPO minibatch to fit the CPU budget",
            ));
        }
        Ok(())
    }
}

/// Actual optimizer settings. The baseline ignores the symmetry coefficient.
/// Both arms use the same clipped objective, Adam and gradient norm budget.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub epochs: u32,
    pub learning_rate: f64,
    pub clip: f64,
    pub value_coefficient: f64,
    pub symmetry_coefficient: f64,
    pub max_gradient_norm: f64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            epochs: 4,
            learning_rate: 0.003,
            clip: 0.2,
            value_coefficient: 0.5,
            symmetry_coefficient: 0.5,
            max_gradient_norm: 1.,
        }
    }
}

impl Config {
    pub(super) fn validate(self) -> Result<(), Error> {
        if self.epochs == 0
            || !(0.0..1.).contains(&self.clip)
            || self.clip == 0.
            || ![self.learning_rate, self.max_gradient_norm]
                .iter()
                .all(|x| x.is_finite() && *x > 0.)
            || ![self.value_coefficient, self.symmetry_coefficient]
                .iter()
                .all(|x| x.is_finite() && *x >= 0.)
        {
            return Err(Error::Invalid("invalid PPO settings"));
        }
        Ok(())
    }
}

/// Never estimated from generated samples. Observation normalization,
/// if any, is fixed by the collection model before these transitions
/// are recorded. Only the advantages are standardized for PPO.
#[derive(Debug, Clone, PartialEq)]
pub struct Statistics {
    pub observation_mean: Vec<f64>,
    pub observation_std: Vec<f64>,
    pub advantage_mean: f64,
    pub advantage_std: f64,
}

#[derive(Debug, Clone, Copy, Default)]
struct Moments {
    mean: f64,
    m2: f64,
    mass: f64,
}
impl Moments {
    fn push(&mut self, x: f64, w: f64) -> Result<(), Error> {
        self.mass = finite(self.mass + w)?;
        let d = x - self.mean;
        self.mean = finite(self.mean + d * (w / self.mass))?;
        self.m2 = finite(self.m2 + w * d * (x - self.mean))?;
        Ok(())
    }
    fn std(self) -> Result<f64, Error> {
        finite(self.m2 / self.mass).map(|x| x.max(0.).sqrt())
    }
}

impl Statistics {
    fn originals(originals: &[Sample], width: usize) -> Result<(Self, f64), Error> {
        let mut observations = vec![Moments::default(); width];
        let mut advantage = Moments::default();
        for s in originals {
            let x = &s.transition;
            if !x.reward.is_finite()
                || !x.value_estimate.is_finite()
                || !s.value_target.is_finite()
                || !s.log_prob.is_finite()
                || !s.dt_sim.value().is_finite()
                || s.dt_sim.value() <= 0.
                || s.environment_steps == 0
            {
                return Err(Error::Invalid("invalid PPO sample"));
            }
            advantage.push(s.advantage, s.weight)?;
            for (m, &v) in observations.iter_mut().zip(&x.obs) {
                m.push(v, s.weight)?;
            }
        }
        Ok((
            Self {
                observation_mean: observations.iter().map(|m| m.mean).collect(),
                observation_std: observations
                    .into_iter()
                    .map(Moments::std)
                    .collect::<Result<_, _>>()?,
                advantage_mean: advantage.mean,
                advantage_std: advantage.std()?,
            },
            advantage.mass,
        ))
    }
}

/// Frozen, owned collection. No mutation of parameters after construction
/// can alter a row's denominator, signed images or original statistics.
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    admission: Admission,
    rows: Vec<Image>,
    statistics: Statistics,
    width: usize,
    mass: f64,
}

impl Batch {
    pub fn freeze(
        model: &ActorCritic,
        declared: &Admission,
        originals: &[Sample],
    ) -> Result<Self, Error> {
        Self::freeze_checked(model, declared.confirmed(originals)?, originals)
    }

    fn freeze_checked(
        model: &ActorCritic,
        admission: Admission,
        originals: &[Sample],
    ) -> Result<Self, Error> {
        let elements = if admission.tying == Tying::Augmentation {
            admission.elements()
        } else {
            // Parameter tying consumes each measured row once.
            &[0][..]
        };
        let count = originals.len().saturating_mul(elements.len());
        model.validate(&admission, count)?;
        let (statistics, mass) = Statistics::originals(originals, model.actor.in_dim)?;
        let mut rows = Vec::with_capacity(count);
        for (original, s) in originals.iter().enumerate() {
            for &element in elements {
                let mut sample = s.clone();
                let tr = &mut sample.transition;
                tr.obs = admission.observation(element, &tr.obs)?;
                sample.next_obs = admission.observation(element, &s.next_obs)?;
                tr.action = admission.latent(element, &tr.action)?;
                let behavior = model.evaluate(&tr.obs)?;
                let log_prob = density(&behavior.mean, &admission.axes, &tr.action)?;
                if element == 0
                    && (s.log_prob.to_bits() != log_prob.to_bits()
                        || tr.value_estimate.to_bits() != behavior.value.to_bits())
                {
                    return Err(Error::Stale { tick: tr.tick });
                }
                tr.value_estimate = behavior.value;
                sample.log_prob = log_prob;
                rows.push(Image {
                    element,
                    original,
                    sample,
                });
            }
        }
        let width = elements.len();
        Ok(Self {
            admission,
            rows,
            statistics,
            width,
            mass,
        })
    }
    #[must_use]
    pub fn images(&self) -> &[Image] {
        &self.rows
    }
    #[must_use]
    pub const fn statistics(&self) -> &Statistics {
        &self.statistics
    }
    #[must_use]
    pub const fn admission(&self) -> &Admission {
        &self.admission
    }
    fn ratio(&self, image: &Image, evaluation: &Evaluation) -> Result<f64, Error> {
        let log = density(
            &evaluation.mean,
            &self.admission.axes,
            &image.sample.transition.action,
        )?;
        finite((log - image.sample.log_prob).exp())
    }
    pub fn importance_ratios(&self, model: &ActorCritic) -> Result<Vec<f64>, Error> {
        model.validate(&self.admission, self.rows.len())?;
        self.rows
            .iter()
            .map(|image| {
                let ev = model.evaluate(&image.sample.transition.obs)?;
                self.ratio(image, &ev)
            })
            .collect()
    }
}

/// An update includes one behaviour pass before all epochs and separate
/// post-fit residual measurements. A forward/backward counts one network
/// on one row. Actor and critic therefore each contribute one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cost {
    pub original_transitions: u64,
    pub environment_steps: u64,
    pub simulated_time: Time,
    pub synthetic_transitions: u64,
    pub freeze_forwards: u64,
    pub update_forwards: u64,
    pub backwards: u64,
    pub diagnostic_forwards: u64,
    pub epochs: u32,
    pub elapsed: Duration,
}

/// Counts exclude collection on both arms. The multiplier includes
/// preparation and gradient work. Elapsed time includes diagnostics.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub tying: Tying,
    /// Absent if there were no admissible nonidentity probes.
    pub symmetry_residual: Option<f64>,
    pub elements_used: Vec<usize>,
    pub elements_dropped: Vec<Dropped>,
    /// Measured on the behavior policy. This includes only additional
    /// exclusions beyond those already rejected by the declared law.
    pub behavior_dropped: Vec<Dropped>,
    pub update_cost_multiplier: f64,
    pub cost: Cost,
    /// Last training loss before applying the last gradient.
    pub objective: f64,
    pub symmetry_loss: f64,
    pub statistics: Statistics,
}

fn values(net: &MlpPolicy) -> impl Iterator<Item = &f64> {
    net.w1.iter().chain(&net.b1).chain(&net.w2).chain(&net.b2)
}
fn values_mut(net: &mut MlpPolicy) -> impl Iterator<Item = &mut f64> {
    net.w1
        .iter_mut()
        .chain(&mut net.b1)
        .chain(&mut net.w2)
        .chain(&mut net.b2)
}

impl ActorCritic {
    fn zeroed(&self) -> Self {
        let mut zero = self.clone();
        for x in values_mut(&mut zero.actor).chain(values_mut(&mut zero.critic)) {
            *x = 0.;
        }
        zero
    }
    fn weights(&self) -> impl Iterator<Item = &f64> {
        values(&self.actor).chain(values(&self.critic))
    }
    fn weights_mut(&mut self) -> impl Iterator<Item = &mut f64> {
        values_mut(&mut self.actor).chain(values_mut(&mut self.critic))
    }

    /// Mean relative residual on held-out observations and every
    /// nonidentity member of the admitted group, also for the baseline.
    /// The minimum reference norm is 1e-12 in latent action units.
    pub fn residual(
        &self,
        admission: &Admission,
        observations: &[Vec<f64>],
    ) -> Result<Option<f64>, Error> {
        self.validate(admission, 1)?;
        residual(self, admission, observations.iter().map(Vec::as_slice)).map(|(r, _)| r)
    }
}

fn residual<'a>(
    model: &ActorCritic,
    admission: &Admission,
    observations: impl Iterator<Item = &'a [f64]>,
) -> Result<(Option<f64>, u64), Error> {
    if admission.elements().len() == 1 {
        return Ok((None, 0));
    }
    let (mut sum, mut count, mut forwards) = (0., 0_u64, 0_u64);
    for observation in observations {
        let y = model.actor.forward(observation)?;
        forwards += 1;
        let norm = y.iter().fold(0.0_f64, |n, &x| n.hypot(x)).max(1e-12);
        for &g in &admission.elements()[1..] {
            let x = admission.observation(g, observation)?;
            let actual = model.actor.forward(&x)?;
            forwards += 1;
            let expected = admission.latent(g, &y)?;
            let error = actual
                .iter()
                .zip(&expected)
                .fold(0.0_f64, |n, (a, b)| n.hypot(a - b));
            sum = finite(sum + error / finite(norm)?)?;
            count += 1;
        }
    }
    if forwards == 0 {
        return Err(Error::Invalid("empty diagnostic set"));
    }
    Ok((Some(sum / count as f64), forwards))
}

/// Reverse the exact MlpPolicy inference, including output scaling and
/// the optional output tanh. Accumulate into shared parameter gradients.
fn backward(
    net: &MlpPolicy,
    grad: &mut MlpPolicy,
    obs: &[f64],
    hidden: &[f64],
    out: &[f64],
    cotangent: &[f64],
) {
    let mut dh = vec![0.; net.hidden_dim];
    for (i, (&dy, &y)) in cotangent.iter().zip(out).enumerate() {
        let slope = if net.bounded_output {
            1. - (y / net.action_scale).powi(2)
        } else {
            1.
        };
        let d = dy * net.action_scale * slope;
        grad.b2[i] += d;
        for (j, &h) in hidden.iter().enumerate() {
            let k = i * net.hidden_dim + j;
            grad.w2[k] += d * h;
            dh[j] += d * net.w2[k];
        }
    }
    for (i, (&dy, &h)) in dh.iter().zip(hidden).enumerate() {
        let d = dy * (1. - h * h);
        grad.b1[i] += d;
        for (j, &x) in obs.iter().enumerate() {
            grad.w1[i * net.in_dim + j] += d * x;
        }
    }
}

struct Loss {
    total: f64,
    symmetry: f64,
    gradient: ActorCritic,
}

impl Batch {
    fn loss(&self, model: &ActorCritic, cfg: Config) -> Result<Loss, Error> {
        let data = self
            .rows
            .iter()
            .map(|row| model.evaluate(&row.sample.transition.obs))
            .collect::<Result<Vec<_>, _>>()?;
        let axes = &self.admission.axes;
        let mut d_actor = vec![vec![0.; model.actor.out_dim]; self.rows.len()];
        let mut d_critic = vec![0.; self.rows.len()];
        let mut symmetry = 0.;
        let mut objective = 0.;
        for (i, (row, e)) in self.rows.iter().zip(&data).enumerate() {
            let s = &row.sample;
            let scale = (s.weight / self.mass) / self.width as f64;
            let advantage = if self.statistics.advantage_std > 1e-12 {
                (s.advantage - self.statistics.advantage_mean) / self.statistics.advantage_std
            } else {
                0.
            };
            let ratio = self.ratio(row, e)?;
            let clipped = ratio.clamp(1. - cfg.clip, 1. + cfg.clip);
            let plain = ratio * advantage;
            let bounded = clipped * advantage;
            let value_error = e.value - s.value_target;
            objective += scale
                * (-plain.min(bounded) + 0.5 * cfg.value_coefficient * value_error * value_error);
            if plain <= bounded {
                for (j, a) in axes.iter().enumerate() {
                    let z = (s.transition.action[j] - e.mean[j]) / a.sigma;
                    d_actor[i][j] -= scale * plain * z / a.sigma;
                }
            }
            d_critic[i] += scale * cfg.value_coefficient * value_error;

            // L_sym includes the identity with zero contribution. Pull
            // adjoints back through both branches of the comparison.
            if row.element != 0 {
                let root = row.original * self.width;
                let (_, u) = self.admission.action(row.element)?;
                let other = &data[root];
                let coefficient = scale * cfg.symmetry_coefficient;
                let dv = e.value - other.value;
                symmetry += coefficient * dv * dv;
                d_critic[i] += 2. * coefficient * dv;
                d_critic[root] -= 2. * coefficient * dv;
                for (src, &dst) in u.perm.iter().enumerate() {
                    let sign = f64::from(u.signs[src]);
                    let delta = e.mean[dst] - sign * other.mean[src];
                    symmetry += coefficient * delta * delta;
                    let d = 2. * coefficient * delta;
                    d_actor[i][dst] += d;
                    d_actor[root][src] -= sign * d;
                }
            }
        }
        let mut gradient = model.zeroed();
        for (i, (row, e)) in self.rows.iter().zip(&data).enumerate() {
            let x = &row.sample.transition.obs;
            backward(
                &model.actor,
                &mut gradient.actor,
                x,
                &e.actor_hidden,
                &e.mean,
                &d_actor[i],
            );
            backward(
                &model.critic,
                &mut gradient.critic,
                x,
                &e.critic_hidden,
                &[e.value],
                &[d_critic[i]],
            );
        }
        if gradient.weights().any(|x| !x.is_finite()) {
            return Err(Error::Invalid("nonfinite PPO gradient"));
        }
        Ok(Loss {
            total: finite(objective + symmetry)?,
            symmetry,
            gradient,
        })
    }
}

/// Parameters and Adam moments advance together. Failed admission,
/// stale data or nonfinite arithmetic commits no part of an update.
#[derive(Debug, Clone, PartialEq)]
pub struct Trainer {
    model: ActorCritic,
    first: Vec<f64>,
    second: Vec<f64>,
    fit_output_bias: bool,
    #[cfg(feature = "frontier-equivariant")]
    coordinates: Option<Box<Coordinates>>,
    steps: u32,
}

impl Trainer {
    #[must_use]
    pub fn new(model: ActorCritic) -> Self {
        let n = model.weights().count();
        Self {
            first: vec![0.; n],
            second: vec![0.; n],
            fit_output_bias: true,
            #[cfg(feature = "frontier-equivariant")]
            coordinates: None,
            model,
            steps: 0,
        }
    }

    pub(super) fn dense(model: ActorCritic, fit_output_bias: bool) -> Self {
        let mut trainer = Self::new(model);
        trainer.fit_output_bias = fit_output_bias;
        trainer
    }

    #[cfg(feature = "frontier-equivariant")]
    pub(super) fn tied(coordinates: Coordinates) -> Result<Self, Error> {
        let n = coordinates.theta.len();
        Ok(Self {
            model: coordinates.model()?,
            first: vec![0.; n],
            second: vec![0.; n],
            coordinates: Some(Box::new(coordinates)),
            // The basis itself selects whether to fit the two output biases.
            fit_output_bias: true,
            steps: 0,
        })
    }

    pub(super) fn parameters(&self) -> usize {
        let fixed = if self.fit_output_bias {
            0
        } else {
            self.model.actor.b2.len() + self.model.critic.b2.len()
        };
        self.first.len() - fixed
    }
    #[must_use]
    pub const fn model(&self) -> &ActorCritic {
        &self.model
    }

    fn adam(&mut self, mut grad: ActorCritic, cfg: Config) -> Result<(), Error> {
        self.steps = self
            .steps
            .checked_add(1)
            .ok_or(Error::Invalid("optimizer step overflow"))?;
        let t = i32::try_from(self.steps).map_err(|_| Error::Invalid("optimizer step overflow"))?;
        #[cfg(feature = "frontier-equivariant")]
        if let Some(coordinates) = &mut self.coordinates {
            let raw = coordinates.gradient(&grad)?;
            let norm = raw.iter().fold(0.0_f64, |s, &x| s.hypot(x));
            Self::apply(
                t,
                cfg,
                norm,
                coordinates.theta.iter_mut().zip(&raw),
                &mut self.first,
                &mut self.second,
            )?;
            // One expansion for the whole next epoch and its rollout.
            self.model = coordinates.model()?;
            return Ok(());
        }
        if !self.fit_output_bias {
            grad.actor.b2.fill(0.);
            grad.critic.b2.fill(0.);
        }
        let norm = grad.weights().fold(0.0_f64, |s, &x| s.hypot(x));
        Self::apply(
            t,
            cfg,
            norm,
            self.model.weights_mut().zip(grad.weights()),
            &mut self.first,
            &mut self.second,
        )
    }

    fn apply<'a>(
        t: i32,
        cfg: Config,
        norm: f64,
        updates: impl Iterator<Item = (&'a mut f64, &'a f64)>,
        first: &mut [f64],
        second: &mut [f64],
    ) -> Result<(), Error> {
        let norm = finite(norm)?;
        let scale = if norm > cfg.max_gradient_norm {
            cfg.max_gradient_norm / norm
        } else {
            1.
        };
        let (c1, c2) = (1. - 0.9_f64.powi(t), 1. - 0.999_f64.powi(t));
        let mut updates = updates;
        for (m, v) in first.iter_mut().zip(second) {
            let (weight, &raw) = updates
                .next()
                .ok_or(Error::Invalid("missing optimizer coordinate"))?;
            let g = scale * raw;
            *m = finite(0.9 * (*m) + 0.1 * g)?;
            *v = finite(0.999 * (*v) + 0.001 * g * g)?;
            *weight = finite(*weight - cfg.learning_rate * (*m / c1) / ((*v / c2).sqrt() + 1e-8))?;
        }
        if updates.next().is_some() {
            return Err(Error::Invalid("unexpected optimizer coordinate"));
        }
        Ok(())
    }

    pub fn update(
        &mut self,
        declared: &Admission,
        originals: &[Sample],
        cfg: Config,
    ) -> Result<Report, Error> {
        self.train(declared, originals, cfg, None)
    }

    /// Only the native velocity driver can produce these observations.
    /// Every public caller supplying arbitrary samples goes through freeze.
    pub(super) fn update_with_probe(
        &mut self,
        declared: &Admission,
        originals: &[Sample],
        cfg: Config,
        probe: &super::velocity::Probe,
    ) -> Result<Report, Error> {
        self.train(declared, originals, cfg, Some(probe))
    }

    fn train(
        &mut self,
        declared: &Admission,
        originals: &[Sample],
        cfg: Config,
        probe: Option<&super::velocity::Probe>,
    ) -> Result<Report, Error> {
        let start = Instant::now();
        cfg.validate()?;
        let (batch, behavior_dropped) = if let Some(probe) = probe {
            let permission = probe.confirm(declared, originals)?;
            let dropped = declared.behavior_drops(originals)?;
            (
                Batch::freeze_checked(&self.model, permission, originals)?,
                dropped,
            )
        } else {
            let batch = Batch::freeze(&self.model, declared, originals)?;
            let dropped = batch
                .admission
                .dropped
                .iter()
                .filter(|d| declared.elements().contains(&d.element))
                .cloned()
                .collect();
            (batch, dropped)
        };
        #[cfg(feature = "frontier-equivariant")]
        match (&self.coordinates, declared.tying()) {
            (Some(coords), Tying::Equivariant) => coords.validate(
                &batch.admission.obs,
                batch.admission.elements(),
                &batch.admission.axes,
            )?,
            (Some(_), _) | (None, Tying::Equivariant) => {
                return Err(Error::Invalid(
                    "optimizer does not match the declared tying",
                ));
            }
            _ => {}
        }
        let mut staged = self.clone();
        let (mut objective, mut symmetry_loss) = (0., 0.);
        for _ in 0..cfg.epochs {
            let loss = batch.loss(&staged.model, cfg)?;
            objective = loss.total;
            symmetry_loss = loss.symmetry;
            staged.adam(loss.gradient, cfg)?;
        }
        let (symmetry_residual, diagnostic_forwards) = residual(
            &staged.model,
            &batch.admission,
            originals.iter().map(|s| s.transition.obs.as_slice()),
        )?;
        let original_transitions = originals.len() as u64;
        let effective = batch.rows.len() as u64;
        let environment_steps = originals
            .iter()
            .try_fold(0_u64, |n, s| n.checked_add(u64::from(s.environment_steps)))
            .ok_or(Error::Invalid("environment step count overflow"))?;
        let simulated_time = Time::new(finite(originals.iter().map(|s| s.dt_sim.value()).sum())?);
        let cost = Cost {
            original_transitions,
            environment_steps,
            simulated_time,
            synthetic_transitions: effective - original_transitions,
            freeze_forwards: 2 * effective,
            update_forwards: 2 * effective * u64::from(cfg.epochs),
            backwards: 2 * effective * u64::from(cfg.epochs),
            diagnostic_forwards,
            epochs: cfg.epochs,
            elapsed: start.elapsed(),
        };
        let elements_used = if declared.tying().tied() {
            batch.admission.elements().to_vec()
        } else {
            batch.rows[..batch.width]
                .iter()
                .map(|row| row.element)
                .collect()
        };
        let work = cost.freeze_forwards + cost.update_forwards + cost.backwards;
        let baseline = 2 * original_transitions * (1 + 2 * u64::from(cfg.epochs));
        *self = staged;
        Ok(Report {
            tying: declared.tying(),
            symmetry_residual,
            elements_used,
            elements_dropped: batch.admission.dropped,
            behavior_dropped,
            update_cost_multiplier: work as f64 / baseline as f64,
            cost,
            objective,
            symmetry_loss,
            statistics: batch.statistics,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{DropReason, World};
    use super::*;
    use crate::Transition;
    use frob_algebra::FiniteGroup;
    use frob_algebra::group::context::{
        Anchor, BodyLayout, Channel, Direction, Joint, Module, Observation, Support,
    };
    use frob_control::symmetry::use_group::Twist;
    use frob_core::{id::hash_blob, m1_contracts::ModelId};
    use frob_spec::VerdictKind;

    fn permit(tying: Tying) -> Admission {
        let model = ModelId::from_canonical_bytes(b"ppo signed pair");
        let sites = [1, -1]
            .map(|side| Module {
                at: Anchor::Grid([0, 100_000 * side, 0]),
                card: hash_blob(b"arm"),
                joints: vec![Joint {
                    axis: Direction { axis: 0, sign: 1 },
                    limits: [-1, 1],
                    gear: 1,
                    motor_direction: 1,
                    actuator_card: hash_blob(b"drive"),
                }],
            })
            .to_vec();
        let obs = BodyLayout {
            model: model.clone(),
            candidates: FiniteGroup::C2,
            chassis_moments: [1, 2, 3],
            sites,
        }
        .discover()
        .unwrap()
        .observe(Observation {
            model,
            sensors: vec![Channel::Position(0), Channel::Position(1)],
            actuators: vec![0, 1],
            calibration: Some(vec![]),
            payload: Some(vec![]),
            task: Some(vec![]),
            soles: Some(vec![hash_blob(b"rubber"); 2]),
        })
        .unwrap();
        let world = World {
            gravity: [0, 0, -1],
            patch: vec![],
            support: vec![
                Support {
                    loaded: true,
                    slipping: false,
                    phase: 0
                };
                2
            ],
            command: Twist {
                linear: [0; 3],
                angular: [0; 3],
            },
            multiplicity: 1,
        };
        Admission::declare(
            &obs,
            &[world],
            &[Axis {
                lower: -0.2,
                upper: 0.2,
                sigma: 0.35,
            }; 2],
            tying,
        )
        .unwrap()
    }

    fn model(tied: bool) -> ActorCritic {
        let actor = MlpPolicy::new(
            2,
            2,
            2,
            if tied {
                vec![1., 0., 0., 1.]
            } else {
                vec![1., 0.2, 0., 1.]
            },
            vec![0.; 2],
            vec![0.4, 0.1, 0.1, 0.4],
            vec![0.; 2],
            1.3,
            true,
        )
        .unwrap();
        let critic = MlpPolicy::new(
            2,
            2,
            1,
            vec![1., 0., 0., 1.],
            vec![0.; 2],
            if tied {
                vec![0.3, -0.3]
            } else {
                vec![0.3, -0.2]
            },
            vec![0.2],
            0.75,
            false,
        )
        .unwrap();
        ActorCritic::new(actor, critic).unwrap()
    }

    fn originals(model: &ActorCritic, permit: &Admission) -> Vec<Sample> {
        let states = [[0.1, -0.3], [0.5, 0.7], [-0.3, 0.2], [-0.9, -0.1]];
        states
            .into_iter()
            .enumerate()
            .map(|(i, obs)| {
                let draw = model.draw(permit, &obs, &[1.5, -2.5]).unwrap();
                let done = i == 3;
                Sample {
                    transition: Transition {
                        tick: i as u64,
                        obs: obs.to_vec(),
                        action: draw.latent,
                        reward: 1.,
                        value_estimate: draw.value,
                        done,
                        task_verdict: VerdictKind::Pass,
                    },
                    next_obs: states[(i + 1) % 4].to_vec(),
                    log_prob: draw.log_prob,
                    dt_sim: Time::new(0.02),
                    environment_steps: 8,
                    weight: 1.,
                    advantage: i as f64,
                    value_target: 0.25 * i as f64,
                }
            })
            .collect()
    }

    #[test]
    fn augment_frozen_policy_ratio_one_on_images() {
        let policy = model(false);
        let a = permit(Tying::Augmentation);
        let originals = originals(&policy, &a);
        let b = Batch::freeze(&policy, &a, &originals).unwrap();
        assert_eq!(b.images().len(), 8);
        assert!(
            b.importance_ratios(&policy)
                .unwrap()
                .iter()
                .all(|r| r.to_bits() == 1.0_f64.to_bits())
        );
        let pair = &b.images()[..2];
        assert_ne!(pair[0].sample.log_prob, pair[1].sample.log_prob);
        let x = &pair[0].sample.transition.action;
        assert!(x.iter().any(|y| y.abs() > 0.2));
        assert_eq!(pair[1].sample.transition.action, [-x[1], -x[0]]);
        let clipped = a.clipped(x).unwrap();
        assert_eq!(
            a.latent(1, &clipped).unwrap(),
            a.clipped(&pair[1].sample.transition.action).unwrap()
        );
    }

    #[test]
    fn symmetry_loss_zero_for_equivariant_network() {
        let policy = model(true);
        let a = permit(Tying::Augmentation);
        let b = Batch::freeze(&policy, &a, &originals(&policy, &a)).unwrap();
        assert!(b.loss(&policy, Config::default()).unwrap().symmetry < 1e-28);
    }

    #[test]
    fn symmetry_loss_gradient_fd() {
        let policy = model(false);
        let a = permit(Tying::Augmentation);
        let b = Batch::freeze(&policy, &a, &originals(&policy, &a)).unwrap();
        let cfg = Config::default();
        let objective = b.loss(&policy, cfg).unwrap();
        assert!(objective.symmetry > 0.);
        let eps = 1e-6;
        for (i, &analytic) in objective.gradient.weights().enumerate() {
            let value = |direction: f64| {
                let mut adjusted = policy.clone();
                *adjusted.weights_mut().nth(i).unwrap() += direction * eps;
                b.loss(&adjusted, cfg).unwrap().total
            };
            let fd = (value(1.) - value(-1.)) / (2. * eps);
            assert!(
                (fd - analytic).abs() < 2e-7,
                "parameter {i}, fd={fd}, analytic={analytic}"
            );
        }
    }

    #[cfg(feature = "frontier-equivariant")]
    #[test]
    fn free_coordinate_ppo_pullback_and_first_clipped_adam_step() {
        let permit = permit(Tying::Equivariant);
        let mut dense = model(false);
        // The velocity profile has a linear, unit-scaled latent head.
        dense.actor.action_scale = 1.;
        dense.actor.bounded_output = false;
        dense.critic.action_scale = 1.;
        let coordinates = Coordinates::new(&permit.obs, &permit.axes, &dense, true).unwrap();
        let model = coordinates.model().unwrap();
        let rows = originals(&model, &permit);
        let batch = Batch::freeze(&model, &permit, &rows).unwrap();
        let config = Config {
            epochs: 1,
            max_gradient_norm: 0.03,
            ..Default::default()
        };
        let loss = batch.loss(&model, config).unwrap();
        let gradient = coordinates.gradient(&loss.gradient).unwrap();
        assert_eq!(gradient.len(), coordinates.theta.len());
        assert!(gradient.len() < dense.weights().count());
        for (i, &g) in gradient.iter().enumerate() {
            let value = |delta: f64| {
                let mut neighbor = coordinates.clone();
                neighbor.theta[i] += delta;
                batch
                    .loss(&neighbor.model().unwrap(), config)
                    .unwrap()
                    .total
            };
            let fd = (value(1e-6) - value(-1e-6)) / 2e-6;
            assert!((fd - g).abs() < 2e-7, "free parameter {i}: {fd} vs {g}");
        }
        let norm = gradient.iter().map(|v| v * v).sum::<f64>().sqrt();
        assert!(norm > config.max_gradient_norm);
        let mut trainer = Trainer::tied(coordinates.clone()).unwrap();
        let report = trainer.update(&permit, &rows, config).unwrap();
        assert_eq!(report.cost.synthetic_transitions, 0);
        let updated = &trainer.coordinates.as_ref().unwrap().theta;
        for (i, &raw) in gradient.iter().enumerate() {
            let g = raw * config.max_gradient_norm / norm;
            let expected = coordinates.theta[i] - config.learning_rate * g / (g.abs() + 1e-8);
            assert!((updated[i] - expected).abs() < 1e-13);
            assert!((trainer.first[i] - 0.1 * g).abs() < 1e-14);
            assert!((trainer.second[i] - 0.001 * g * g).abs() < 1e-14);
        }
    }

    #[test]
    fn normalization_over_originals_only() {
        let p = model(false);
        let a = permit(Tying::Augmentation);
        let original = originals(&p, &a);
        let batch = Batch::freeze(&p, &a, &original).unwrap();
        let stats = batch.statistics();
        assert!((stats.advantage_mean - 1.5).abs() < 1e-15);
        let direct = original.iter().map(|s| s.transition.obs[0]).sum::<f64>() / 4.;
        let pooled = batch
            .images()
            .iter()
            .map(|s| s.sample.transition.obs[0])
            .sum::<f64>()
            / 8.;
        assert!((stats.observation_mean[0] - direct).abs() < 1e-15);
        assert!((pooled - direct).abs() > 0.01);
        let ordinary = Batch::freeze(&p, &permit(Tying::None), &original).unwrap();
        assert_eq!(ordinary.statistics(), stats);
    }

    #[test]
    fn compute_multiplier_reported() {
        let p = model(false);
        let a = permit(Tying::Augmentation);
        let original = originals(&p, &a);
        let mut augmented = Trainer::new(p.clone());
        let report = augmented.update(&a, &original, Config::default()).unwrap();
        let base = Trainer::new(p.clone())
            .update(&permit(Tying::None), &original, Config::default())
            .unwrap();
        assert_eq!(base.update_cost_multiplier, 1.);
        assert_eq!(report.update_cost_multiplier, 2.);
        assert_eq!(base.cost.synthetic_transitions, 0);
        assert_eq!(report.cost.synthetic_transitions, 4);
        assert_eq!(report.cost.original_transitions, 4);
        assert_eq!(report.cost.environment_steps, 32);
        assert_eq!(base.cost.environment_steps, report.cost.environment_steps);
        assert_eq!(report.cost.freeze_forwards, 16);
        assert_eq!(report.cost.update_forwards, 64);
        assert_eq!(report.cost.backwards, 2 * base.cost.backwards);
        assert_eq!(report.cost.diagnostic_forwards, 8);
        assert_eq!(report.elements_used, [0, 1]);
        assert_ne!(augmented.model().actor(), p.actor());
        assert_ne!(augmented.model().critic(), p.critic());
        let before = augmented.clone();
        assert!(matches!(
            augmented.update(&a, &original, Config::default()),
            Err(Error::Stale { .. })
        ));
        assert_eq!(before, augmented);
    }

    #[test]
    fn weightless_outlier_cannot_hide_a_broken_reflection() {
        let policy = model(false);
        let aug = permit(Tying::Augmentation);
        let mut sample = originals(&policy, &aug)[0].clone();
        sample.transition.done = true;
        sample.transition.obs = vec![1., 1.];
        let mut samples = vec![sample.clone(); 64];
        assert!(matches!(aug.confirmed(&samples), Err(Error::Trivial(_))));
        sample.transition.obs = vec![1e20, 1e20];
        sample.weight = 1e-80;
        samples.push(sample);
        for _ in 0..2 {
            assert!(matches!(aug.confirmed(&samples), Err(Error::Trivial(_))));
            samples.reverse();
        }
    }

    #[test]
    fn repeated_ticks_are_not_independent_world_draws() {
        let policy = model(false);
        let aug = permit(Tying::Augmentation);
        let mut samples = Vec::new();
        let source = &originals(&policy, &aug)[0];
        for side in [-1., -1., -1., 1.] {
            for i in 0..100 {
                let mut sample = source.clone();
                sample.transition.obs = vec![side, side];
                sample.transition.done = i == 99;
                samples.push(sample);
            }
        }
        assert_eq!(aug.confirmed(&samples).unwrap().elements(), [0, 1]);
        for sample in &mut samples {
            sample.transition.done = true;
        }
        assert!(matches!(aug.confirmed(&samples), Err(Error::Trivial(_))));
    }

    #[test]
    fn original_statistics_can_revoke_an_element_and_preserve_a_warning() {
        let p = model(false);
        let baseline = permit(Tying::None);
        let aug = permit(Tying::Augmentation);
        let mut samples = originals(&p, &baseline);
        for sample in &mut samples {
            sample.transition.obs = vec![1., 1.];
        }
        let result = baseline.confirmed(&samples).unwrap();
        assert_eq!(result.elements(), [0]);
        assert_eq!(p.residual(&result, &[vec![1., 1.]]).unwrap(), None);
        assert!(matches!(
            result.dropped()[0].reason,
            DropReason::Statistics { moment: 1, .. }
        ));
        assert!(matches!(aug.confirmed(&samples), Err(Error::Trivial(_))));
        for (i, s) in samples.iter_mut().enumerate() {
            s.transition.obs = vec![if i % 2 == 0 { 1. } else { -1. }, 0.];
        }
        let result = baseline.confirmed(&samples).unwrap();
        assert!(matches!(
            result.dropped()[0].reason,
            DropReason::Statistics { moment: 2, .. }
        ));
    }
}
