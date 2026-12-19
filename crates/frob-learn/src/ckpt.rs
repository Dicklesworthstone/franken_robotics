//! Inference contracts for the native CPU velocity learner. Tensor bytes
//! are handled by the existing optional frob-weights bridge. A checkpoint
//! must match the entire input and output contract before replay.
use crate::policy::augmentation::{
    ActorCritic, Error as TrainError, Tying,
    velocity::{self, Cohort, Control, Evaluation, Plan, Run, Split},
};
use frob_core::id::{Blake3, hash_blob};
use frob_core::proof::CanonicalEncoder;
use std::fmt;

mod manifest;
pub use manifest::PolicyManifest;

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    Invalid(&'static str),
    Mapping { role: String, reason: &'static str },
    Training(TrainError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => f.write_str(reason),
            Self::Mapping { role, reason } => {
                write!(f, "FROB-REF-531: policy role {role} failed {reason}")
            }
            Self::Training(error) => error.fmt(f),
        }
    }
}
impl std::error::Error for Error {}
impl From<TrainError> for Error {
    fn from(error: TrainError) -> Self {
        Self::Training(error)
    }
}
impl From<frob_core::canon::CanonError> for Error {
    fn from(_: frob_core::canon::CanonError) -> Self {
        Self::Invalid("invalid canonical checkpoint field")
    }
}

/// Roles are assigned by the planar design. Offsets, scale and bounds
/// use decimal SI in the given unit. The policy consumes dimensionless
/// (measurement - offset) / scale and emits dimensionless latent speeds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Channel {
    pub role: String,
    pub unit: &'static str,
    pub sign: i8,
    pub bounds: Option<[&'static str; 2]>,
    pub offset: &'static str,
    pub scale: &'static str,
    pub rate_hz: [u32; 2],
}

fn observation(
    role: &str,
    unit: &'static str,
    offset: &'static str,
    scale: &'static str,
) -> Channel {
    Channel {
        role: role.into(),
        unit,
        sign: 1,
        bounds: None,
        offset,
        scale,
        rate_hz: [5, 1],
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Channels {
    cohort: Cohort,
    pub observations: Vec<Channel>,
    pub actions: Vec<Channel>,
}

impl Channels {
    /// The canonical role order matches the simulator's declared sensor
    /// and actuator layout. Caller order is resolved independently.
    #[must_use]
    pub fn velocity() -> Self {
        Self::for_cohort(Cohort::FrontLidar)
    }

    /// Include the design even when two different payloads happen to have
    /// the very same channel roles, rates and array dimensions.
    #[must_use]
    pub fn for_cohort(cohort: Cohort) -> Self {
        let mut observations = vec![
            observation("command.vx", "m/s", "0", "0.4"),
            observation("command.vy", "m/s", "0", "0.1"),
            observation("command.yaw_rate", "rad/s", "0", "0.25"),
            observation("body.vx", "m/s", "0", "0.4"),
            observation("body.vy", "m/s", "0", "0.14"),
            observation("body.yaw_rate", "rad/s", "0", "0.35"),
            observation("gravity.x", "m/s^2", "0", "0.1"),
            observation("gravity.y", "m/s^2", "0", "0.1"),
            observation("traction.left", "1", "0.92", "0.4"),
            observation("traction.right", "1", "0.92", "0.4"),
        ];
        let mut actions = Vec::with_capacity(velocity::ACTIONS);
        for i in 0..4 {
            observations.push(observation(&format!("leg[{i}].stance"), "1", "0", "1"));
            for drive in ["pitch", "roll"] {
                actions.push(Channel {
                    bounds: Some(["-0.64", "0.64"]),
                    ..observation(&format!("leg[{i}].{drive}"), "m/s", "0", "0.48")
                });
            }
        }
        observations.push(observation(
            cohort.observation_names()[14],
            "m",
            "3.45",
            "1.05",
        ));
        Self {
            cohort,
            observations,
            actions,
        }
    }
}

fn positions(source: &[Channel], target: &[Channel]) -> Result<Vec<usize>, Error> {
    let mut positions = Vec::with_capacity(source.len());
    for required in source {
        let fail = |reason| Error::Mapping {
            role: required.role.clone(),
            reason,
        };
        let mut hits = target
            .iter()
            .enumerate()
            .filter(|(_, ch)| ch.role == required.role);
        let (i, actual) = hits.next().ok_or_else(|| fail("missing role"))?;
        if hits.next().is_some() {
            return Err(fail("duplicate role"));
        }
        if actual.unit != required.unit {
            return Err(fail("unit"));
        }
        if actual.sign != required.sign {
            return Err(fail("sign"));
        }
        if actual.bounds != required.bounds {
            return Err(fail("bounds"));
        }
        let ([a, b], [c, d]) = (actual.rate_hz, required.rate_hz);
        if b == 0 || u64::from(a) * u64::from(d) != u64::from(b) * u64::from(c) {
            return Err(fail("sampling rate"));
        }
        if (actual.scale, actual.offset) != (required.scale, required.offset) {
            return Err(fail("normalizer"));
        }
        positions.push(i);
    }
    if source.len() != target.len() {
        return Err(Error::Invalid("unmapped channel"));
    }
    Ok(positions)
}

#[derive(Debug, Clone)]
pub struct BoundPolicy {
    cohort: Cohort,
    tied_elements: Option<Vec<usize>>,
    model: ActorCritic,
    observations: Vec<usize>,
    actions: Vec<usize>,
}

impl BoundPolicy {
    /// Input and output have the target's ordering. No actuator command
    /// is authorized here. Clipping belongs to the registered action law.
    pub fn latent(&self, normalized: &[f64]) -> Result<Vec<f64>, Error> {
        if normalized.len() != self.observations.len() || normalized.iter().any(|x| !x.is_finite())
        {
            return Err(Error::Invalid("invalid normalized observation"));
        }
        let input = self
            .observations
            .iter()
            .map(|&i| normalized[i])
            .collect::<Vec<_>>();
        let latent = self
            .model
            .actor()
            .forward(&input)
            .map_err(TrainError::from)?;
        let mut target = vec![0.; self.actions.len()];
        for (&i, v) in self.actions.iter().zip(latent) {
            target[i] = v;
        }
        Ok(target)
    }

    /// The built-in simulator uses canonical order. A binding to a
    /// differently ordered design can only be queried via `latent`.
    pub fn evaluate(&self, seed: u64, split: Split, plan: &Plan) -> Result<Evaluation, Error> {
        if plan.cohort != self.cohort {
            return Err(Error::Mapping {
                role: "group.obs".into(),
                reason: "calibration or payload changed",
            });
        }
        // Bind the task distribution, not an individual held-out world.
        // An intentionally asymmetric scene is still a valid probe of
        // the original policy. Changing the task's symmetry law is an edit.
        if let Some(expected) = &self.tied_elements
            && velocity::preview(seed, Tying::None, plan)?.elements() != expected.as_slice()
        {
            return Err(Error::Mapping {
                role: "group.obs".into(),
                reason: "the target task no longer preserves the tied generators",
            });
        }
        if self.observations.iter().enumerate().any(|(i, &j)| i != j)
            || self.actions.iter().enumerate().any(|(i, &j)| i != j)
        {
            return Err(Error::Invalid("unexpected channel order"));
        }
        Ok(velocity::evaluate(
            seed,
            split,
            Control::Learned(&self.model),
            plan,
        )?)
    }
}

pub fn head_norm(model: &ActorCritic) -> Result<f64, Error> {
    let actor = model.actor();
    let norm = actor
        .w2
        .iter()
        .chain(&actor.b2)
        .fold(0.0_f64, |sum, &x| sum.hypot(x));
    if !norm.is_finite() || norm <= 0. {
        return Err(Error::Invalid("empty or nonfinite policy head"));
    }
    Ok(norm)
}

impl PolicyManifest {
    pub fn bind(&self, model: ActorCritic, target: &Channels) -> Result<BoundPolicy, Error> {
        self.check_model(&model)?;
        if self.cohort() != target.cohort {
            return Err(Error::Mapping {
                role: "group.obs".into(),
                reason: "calibration or payload changed",
            });
        }
        let source = Channels::for_cohort(self.cohort());
        Ok(BoundPolicy {
            cohort: self.cohort(),
            tied_elements: self.tying().tied().then(|| self.elements()).transpose()?,
            model,
            observations: positions(&source.observations, &target.observations)?,
            actions: positions(&source.actions, &target.actions)?,
        })
    }
}

/// Reconstruct the exact training prefix behind a snapshot. Public
/// diagnostic fields therefore cannot silently substitute another
/// checkpoint's trajectory or a different augmentation configuration.
fn prefix(run: &Run, index: usize) -> Result<Blake3, Error> {
    let ck = run
        .checkpoints
        .get(index)
        .ok_or(Error::Invalid("unknown checkpoint"))?;
    let invalid = Error::Invalid("inconsistent training prefix");
    let declared = velocity::preview(run.seed, run.tying, &run.plan)?;
    if run.plan.schedule.get(index) != Some(&ck.episodes) || ck.episodes == 0 {
        return Err(invalid);
    }
    let episodes = ck.episodes as usize;
    let count = (ck.episodes / run.plan.episodes_per_update) as usize;
    let originals = u64::from(ck.episodes) * u64::from(velocity::HORIZON);
    let elements = if run.tying == Tying::None {
        &[0][..]
    } else {
        declared.elements()
    };
    let images = if run.tying == Tying::Augmentation {
        elements.len() as u64 - 1
    } else {
        0
    };
    let reports = run.updates.get(..count).ok_or(invalid.clone())?;
    if count == 0
        || ck.work.updates != count as u64
        || ck.work.original_transitions != originals
        || ck.work.synthetic_transitions != originals * images
        || ck.work.free_parameters != velocity::parameter_count(run.tying, &run.plan)?
        || ck.work.optimizer_steps != count as u64 * u64::from(run.plan.optimizer.epochs)
        || ck.work.expansions != u64::from(run.tying.tied()) * (1 + ck.work.optimizer_steps)
        || ck.work.pullbacks != u64::from(run.tying.tied()) * ck.work.optimizer_steps
        || ck.work.physical.environment_steps != originals * 80
        || reports.last() != Some(&ck.latest)
        || reports
            .iter()
            .any(|r| r.tying != run.tying || r.elements_used != elements)
        || ck.model_id == run.initial_model_id
        || ck.model_id != velocity::model_id(&ck.model)
    {
        return Err(invalid);
    }
    let mut chain = hash_blob(b"frob.cpu-velocity/prefix/1");
    let mut scenes = CanonicalEncoder::new();
    scenes.tag(b"frob.cpu-velocity/train-split/1");
    for (i, e) in run
        .train_episodes
        .get(..episodes)
        .ok_or(invalid.clone())?
        .iter()
        .enumerate()
    {
        if e.index as usize != i {
            return Err(invalid);
        }
        scenes.blake3(e.world);
        chain = velocity::append_episode(chain, e);
    }
    if chain != ck.trajectory_id {
        return Err(invalid);
    }
    Ok(scenes.finish_digest())
}
