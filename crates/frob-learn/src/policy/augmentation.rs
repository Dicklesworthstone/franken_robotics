//! N23a-32. Signed transition augmentation for a *law* of training
//! worlds. An admission here cannot authorize a control reduction in
//! one of those worlds. Augmentation keeps an unconstrained MLP. Only
//! explicit Frontier tying changes the optimizer's parameter space.
//!
//! Call `Admission::declare` before collection. Each `Trainer::update`
//! confirms the action on measured originals, freezes the behaviour
//! probabilities of their images, then runs the same clipped PPO loop
//! for either arm. Actions here are latent, before motor limits.
use super::{MlpPolicy, PolicyError};
use crate::Transition;
use frob_algebra::group::context::{Breaker, ObsGroup, Subgroup};
use frob_algebra::{AlgebraError, SignedPermOp};
use frob_core::qty::Time;
use std::fmt;

mod admission;
mod ppo;
pub mod velocity;
pub use admission::{Admission, World};
pub use ppo::{ActorCritic, Batch, Config, Cost, Draw, Report, Statistics, Trainer};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tying {
    None,
    Augmentation,
    #[cfg(feature = "frontier-equivariant")]
    Equivariant,
}

impl Tying {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Augmentation => "augmentation",
            #[cfg(feature = "frontier-equivariant")]
            Self::Equivariant => "equivariant",
        }
    }

    #[must_use]
    pub const fn kind(self) -> super::NetKind {
        match self {
            Self::None | Self::Augmentation => super::NetKind::Mlp,
            #[cfg(feature = "frontier-equivariant")]
            Self::Equivariant => super::NetKind::Equivariant,
        }
    }

    #[must_use]
    pub const fn tied(self) -> bool {
        !matches!(self, Self::None | Self::Augmentation)
    }
}
impl std::str::FromStr for Tying {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Error> {
        match s {
            "none" => Ok(Self::None),
            "augmentation" => Ok(Self::Augmentation),
            #[cfg(feature = "frontier-equivariant")]
            "equivariant" => Ok(Self::Equivariant),
            _ => Err(Error::Invalid("unsupported tying option")),
        }
    }
}

/// A diagonal Gaussian in latent coordinates, followed by hard limits.
/// Only this action law has a density implementation here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    pub lower: f64,
    pub upper: f64,
    pub sigma: f64,
}
impl Axis {
    pub(super) fn valid(self) -> bool {
        self.lower.is_finite()
            && self.upper.is_finite()
            && self.lower < self.upper
            && self.sigma.is_finite()
            && self.sigma > 0.
    }
    pub(super) fn signed(self, s: i8) -> Self {
        if s > 0 {
            self
        } else {
            Self {
                lower: -self.upper,
                upper: -self.lower,
                ..self
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropReason {
    Observation(Breaker),
    WorldLaw,
    ActionLaw,
    Statistics { channel: usize, moment: u8 },
    Closure,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dropped {
    pub element: usize,
    pub reason: DropReason,
}

impl DropReason {
    /// Stable reason names in the training status block.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::WorldLaw => "world-law",
            Self::ActionLaw => "action-law",
            Self::Statistics { .. } => "statistics",
            Self::Closure => "closure",
            Self::Observation(why) => match why {
                Breaker::UnknownContext => "unknown-context",
                Breaker::Model => "model",
                Breaker::SensorOrder => "sensor-order",
                Breaker::ActuatorOrder => "actuator-order",
                Breaker::Calibration => "calibration",
                Breaker::Soles => "soles",
                Breaker::Payload => "payload",
                Breaker::Task => "task",
                Breaker::Terrain => "terrain",
                Breaker::Contacts => "contacts",
                Breaker::Gravity => "gravity",
                Breaker::Geometry => "geometry",
                Breaker::JointAxis => "joint-axis",
                Breaker::Transmission => "transmission",
                Breaker::JointLimits => "joint-limits",
                Breaker::Stale => "stale",
            },
        }
    }
}

impl Report {
    /// Append the N23a-32 extension to a status or receipt object. The
    /// caller owns the outer job identity, counters and evidence.
    pub fn write_augmentation(
        &self,
        status: &mut frob_core::canon::Object<'_>,
    ) -> Result<(), frob_core::canon::CanonError> {
        status.object("augmentation", |out| {
            for (name, drops) in [
                ("elements_dropped", &self.elements_dropped),
                ("behavior_dropped", &self.behavior_dropped),
            ] {
                out.array(name, |entries| {
                    for d in drops {
                        entries.push_object(|entry| {
                            if let DropReason::Statistics { channel, moment } = d.reason {
                                entry.int53("channel", channel as i64)?;
                                entry.int53("moment", i64::from(moment))?;
                            }
                            entry.int53("element", d.element as i64)?;
                            entry.str("reason", d.reason.name())
                        })?;
                    }
                    Ok(())
                })?;
            }
            out.array("elements_used", |entries| {
                for &g in &self.elements_used {
                    entries.push_int53(g as i64)?;
                }
                Ok(())
            })?;
            if let Some(r) = self.symmetry_residual {
                out.f64_shortest("symmetry_residual", r)?;
            } else {
                out.null("symmetry_residual")?;
            }
            out.f64_shortest("update_cost_multiplier", self.update_cost_multiplier)
        })
    }
}

/// N23-REF's allocated late row. Diagnostics survive a statistical refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trivial {
    pub elements_dropped: Vec<Dropped>,
}
impl Trivial {
    pub const CODE: frob_core::refusal::RefusalCode = frob_core::refusal::RefusalCode::FrobRef598;
    pub const EXIT: u8 = 3;
    pub const SLUG: &str = "tying-group-trivial";
    pub const POINTER: &str = "tying";
    pub const OBSERVED: &str = "aug order 1";
    pub const REQUIRED: &str = "group of order at least 2";
    pub const REPAIRS: [&str; 2] = [
        "Train with --tying none",
        "Read which element breaks each excluded generator with frob analyze symmetry <design> --task <task> --json, remove that asymmetry and repeat",
    ];
}

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    Invalid(&'static str),
    Trivial(Trivial),
    OutsideGroup(usize),
    Algebra(AlgebraError),
    #[cfg(feature = "frontier-equivariant")]
    Equivariant(super::equivariant::Error),
    Policy(PolicyError),
    Stale {
        tick: u64,
    },
    Contact {
        tick: u32,
        foot: usize,
        residual: f64,
    },
}

impl From<AlgebraError> for Error {
    fn from(value: AlgebraError) -> Self {
        Self::Algebra(value)
    }
}
impl From<PolicyError> for Error {
    fn from(value: PolicyError) -> Self {
        Self::Policy(value)
    }
}
#[cfg(feature = "frontier-equivariant")]
impl From<super::equivariant::Error> for Error {
    fn from(value: super::equivariant::Error) -> Self {
        Self::Equivariant(value)
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(why) => f.write_str(why),
            Self::Trivial(_) => write!(
                f,
                "{} at {} ({}), requires {}",
                Trivial::SLUG,
                Trivial::POINTER,
                Trivial::OBSERVED,
                Trivial::REQUIRED
            ),
            Self::OutsideGroup(g) => write!(f, "element {g} outside admitted training action"),
            Self::Algebra(err) => err.fmt(f),
            #[cfg(feature = "frontier-equivariant")]
            Self::Equivariant(err) => err.fmt(f),
            Self::Policy(err) => err.fmt(f),
            Self::Stale { tick } => write!(f, "stale behaviour at tick {tick}"),
            Self::Contact {
                tick,
                foot,
                residual,
            } => write!(
                f,
                "contact solve failed at tick {tick}, foot {foot}, residual {residual}"
            ),
        }
    }
}
impl std::error::Error for Error {}

/// The transition stores the latent draw. The log density and value
/// must match the collector at that draw. GAE targets come from the
/// original trajectory, with each terminal flag still in place.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub transition: Transition,
    pub next_obs: Vec<f64>,
    pub log_prob: f64,
    pub dt_sim: Time,
    /// Physical integration steps actually consumed by this transition.
    pub environment_steps: u32,
    pub weight: f64,
    pub advantage: f64,
    pub value_target: f64,
}

/// One transformed row. Only evaluate the density of the latent draw,
/// never of the clipped action sent to the environment.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub element: usize,
    pub original: usize,
    pub sample: Sample,
}

fn act(action: &SignedPermOp, values: &[f64]) -> Result<Vec<f64>, Error> {
    if action.perm.len() != values.len() || values.iter().any(|x| !x.is_finite()) {
        return Err(Error::Invalid("invalid signed channel vector"));
    }
    let mut out = vec![0.; values.len()];
    for (src, &dst) in action.perm.iter().enumerate() {
        out[dst] = f64::from(action.signs[src]) * values[src];
    }
    Ok(out)
}
