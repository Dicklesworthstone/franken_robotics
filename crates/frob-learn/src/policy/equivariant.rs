//! Policies on the observation-preserving subgroup (N23a-31).
//!
//! Build the actor and critic from discovered channels. Parameters live
//! in the algebra layer's orthonormal coordinates. Only the expansion
//! changes during training. Sampling acts on independent coordinates of
//! the latent Gaussian, even at a fixed point of the observation action.

mod head;
mod layers;
pub(crate) mod velocity;

use super::augmentation::Axis;
use frob_algebra::{
    AlgebraError, FiniteGroup, SignedPermOp,
    group::context::{Breaker, ObsGroup, Subgroup},
};
use frob_core::id::Blake3;
use frob_core::proof::CanonicalEncoder;
use std::fmt;

pub use head::{Gaussian, Sample};
pub use layers::{Branch, DenseLayer, Expanded, Layer};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Obs,
    Mech,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    Invalid(&'static str),
    Trivial,
    NotObserved {
        generator: usize,
        breaker: Breaker,
        requested: usize,
        observed: usize,
    },
    Mapping,
    ActionLaw {
        channel: usize,
        element: usize,
    },
    Algebra(AlgebraError),
}

impl From<AlgebraError> for Error {
    fn from(e: AlgebraError) -> Self {
        Self::Algebra(e)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => f.write_str(reason),
            Self::Trivial => f.write_str("tying-group-trivial (obs order 1)"),
            Self::NotObserved {
                generator,
                breaker,
                requested,
                observed,
            } => write!(
                f,
                "FROB-REF-161: element {generator} moves {breaker:?} (mech order {requested}, obs order {observed})"
            ),
            Self::Mapping => f.write_str("FROB-REF-531: incompatible equivariant policy binding"),
            Self::ActionLaw { channel, element } => write!(
                f,
                "latent law on channel {channel} is incompatible with element {element}"
            ),
            Self::Algebra(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

type Result<T> = std::result::Result<T, Error>;

/// A verb may request the mechanical group, but even then the builder
/// takes only an ObsGroup. A missing generator takes precedence over the
/// trivial-group diagnostic for explicit requests.
pub fn admit(group: &ObsGroup, request: Request) -> Result<()> {
    let obs = group.elements();
    let mech = group.mechanical().elements();
    if request == Request::Mech
        && let Some(&generator) = mech.elements().iter().find(|&&g| !obs.contains(g))
    {
        return Err(Error::NotObserved {
            generator,
            breaker: group.breaker(generator).unwrap_or(Breaker::UnknownContext),
            requested: mech.elements().len(),
            observed: obs.elements().len(),
        });
    }
    if obs.elements().len() < 2 {
        return Err(Error::Trivial);
    }
    Ok(())
}

#[must_use]
pub fn group_name(group: &Subgroup) -> String {
    match (group.parent(), group.elements().len()) {
        (_, 1) => "identity".into(),
        (_, 2) => "C2".into(),
        (FiniteGroup::D2, 4) => "C2xC2".into(),
        (FiniteGroup::Dn(n), k) if group.elements().iter().any(|&g| g >= n) => {
            if k == 4 {
                "C2xC2".into()
            } else {
                format!("D{}", k / 2)
            }
        }
        (_, k) => format!("C{k}"),
    }
}

fn digest(group: &Subgroup, ops: &[SignedPermOp]) -> Blake3 {
    let mut out = CanonicalEncoder::new();
    out.tag(b"frob.equivariant/representation/1");
    match group.parent() {
        FiniteGroup::C2 => out.str("C2"),
        FiniteGroup::D2 => out.str("D2"),
        FiniteGroup::Dn(n) => {
            out.str("Dn");
            out.usize(n);
        }
    }
    out.usize(ops.len());
    for (op, &id) in ops.iter().zip(group.elements()) {
        out.usize(id);
        out.usize(op.perm.len());
        for (&p, &sign) in op.perm.iter().zip(&op.signs) {
            out.usize(p);
            out.i8(sign);
        }
    }
    out.finish_digest()
}

/// These identities cover both ordered observations, the action, and
/// the learned scalar count. Preserve the model and channel mapping in
/// the enclosing checkpoint as well.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub mech: String,
    pub obs: String,
    pub actor: Blake3,
    pub critic: Blake3,
    pub action: Blake3,
    pub free_parameters: usize,
}

/// Architecture shared between optimizer updates and between evaluation
/// views. The critic can receive a different task-declared sensor tuple
/// if it preserves the same group on the same robot.
#[derive(Debug, Clone)]
pub struct Architecture {
    actor: Branch,
    critic: Branch,
    observed: ObsGroup,
    privileged: ObsGroup,
    manifest: Manifest,
    law: head::Law,
}

impl Architecture {
    pub fn new(
        actor: &ObsGroup,
        critic: &ObsGroup,
        axes: &[Axis],
        hidden_copies: &[usize],
    ) -> Result<Self> {
        admit(actor, Request::Obs)?;
        if actor.mechanical() != critic.mechanical()
            || actor.elements() != critic.elements()
            || actor.key().actuators != critic.key().actuators
            || actor.key().payload != critic.key().payload
            || actor.key().soles != critic.key().soles
            || actor.key().task != critic.key().task
        {
            return Err(Error::Mapping);
        }
        let group = actor.elements();
        let order = group.elements().len();
        let mut observations = Vec::with_capacity(order);
        let mut actions = Vec::with_capacity(order);
        let mut values = Vec::with_capacity(order);
        for &g in group.elements() {
            let (x, u) = actor.channels(g)?;
            observations.push(x.clone());
            actions.push(u.clone());
            values.push(critic.channels(g)?.0.clone());
        }
        let law = head::Law::new(group, &actions, axes)?;
        let shared = layers::hidden(actor, hidden_copies)?;
        let mut cache = frob_algebra::LayerCache::default();
        let policy = Branch::new(&mut cache, actor, &observations, &shared, &actions)?;
        let scalar = vec![SignedPermOp::identity(1); order];
        let value = Branch::new(&mut cache, critic, &values, &shared, &scalar)?;
        Ok(Self {
            manifest: Manifest {
                mech: group_name(actor.mechanical().elements()),
                obs: group_name(group),
                actor: digest(group, &observations),
                critic: digest(group, &values),
                action: digest(group, &actions),
                free_parameters: policy.count() + value.count(),
            },
            actor: policy,
            critic: value,
            observed: actor.clone(),
            privileged: critic.clone(),
            law,
        })
    }

    #[must_use]
    pub const fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Secondary equal-parameter comparison. With a single hidden
    /// layer the two outputs are the only terms that do not scale with
    /// hidden copies. Omit those biases on both arms for an exact match.
    #[must_use]
    pub fn without_output_bias(mut self) -> Self {
        self.actor.without_output_bias();
        self.critic.without_output_bias();
        self.manifest.free_parameters = self.actor.count() + self.critic.count();
        self
    }
    #[must_use]
    pub const fn actor(&self) -> &Branch {
        &self.actor
    }
    #[must_use]
    pub const fn critic(&self) -> &Branch {
        &self.critic
    }
    /// Dispersion is a hyperparameter, held fixed in the matched study.
    /// It contributes no fitted parameter. A coordinate per orbit, rather
    /// than a signed action vector, determines the per-channel log scale.
    #[must_use]
    pub fn log_sigmas(&self) -> &[f64] {
        &self.law.logs
    }

    pub fn check_binding(&self, actor: &ObsGroup, critic: &ObsGroup) -> Result<()> {
        if actor != &self.observed || critic != &self.privileged {
            return Err(Error::Mapping);
        }
        Ok(())
    }

    pub fn expand(&self, theta: &[f64]) -> Result<Expanded> {
        if theta.len() != self.manifest.free_parameters {
            return Err(Error::Invalid("equivariant parameter count mismatch"));
        }
        let (policy, value) = theta.split_at(self.actor.count());
        Ok(Expanded {
            actor: self.actor.expand(policy)?,
            critic: self.critic.expand(value)?,
            law: self.law.clone(),
        })
    }
}
