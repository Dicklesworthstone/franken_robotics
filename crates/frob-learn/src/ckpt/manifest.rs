//! Canonical, bounded velocity policy metadata. Parsing rebuilds the
//! supported contract and requires byte equality. An unknown extension,
//! different network family, changed role or unauthorized flag fails closed.
use super::{Channel, Channels, Error, Run, Tying, head_norm, prefix};
use crate::policy::NetKind;
use crate::policy::augmentation::{
    ActorCritic,
    velocity::{self, Cohort, Plan, Slopes},
};
#[cfg(feature = "frontier-equivariant")]
use crate::policy::equivariant;
use frob_core::canon::{Array, CanonError, CanonWriter, Object};
use frob_core::id::{Blake3, hash_blob};
use frob_core::json::{Json, Limits, admit};

const INVALID: Error = Error::Invalid("unsupported CPU velocity policy manifest");

#[derive(Clone, Debug, PartialEq)]
pub struct PolicyManifest {
    cohort: Cohort,
    fit_output_bias: bool,
    addressed_noise: bool,
    hidden: u32,
    seed: u64,
    setup: Blake3,
    episodes: u32,
    updates: u32,
    sigma: f64,
    tying: Tying,
    slopes: Slopes,
    scenes: Blake3,
    trajectory: Blake3,
    model: Blake3,
}

fn field<'a, 'b>(root: &'a Json<'b>, name: &str) -> Result<&'a Json<'b>, Error> {
    root.get(name).map(|entry| &entry.value).ok_or(INVALID)
}

fn string<'a>(root: &'a Json<'_>, name: &str) -> Result<&'a str, Error> {
    field(root, name)?.as_str().ok_or(INVALID)
}

fn integer(root: &Json<'_>, name: &str) -> Result<u32, Error> {
    field(root, name)?
        .as_int53()
        .ok()
        .and_then(|x| u32::try_from(x).ok())
        .ok_or(INVALID)
}

fn digest(root: &Json<'_>, name: &str) -> Result<Blake3, Error> {
    string(root, name)?.parse().map_err(|_| INVALID)
}

fn channels(out: &mut Array<'_>, source: &[Channel]) -> Result<(), CanonError> {
    for channel in source {
        out.push_object(|row| {
            if let Some([lo, hi]) = channel.bounds {
                row.array("bounds", |values| {
                    values.push_str(lo);
                    values.push_str(hi);
                    Ok(())
                })?;
            }
            row.str("id", &channel.role)?;
            row.str("offset", channel.offset)?;
            row.str(
                "rate_hz",
                &format!("{}/{}", channel.rate_hz[0], channel.rate_hz[1]),
            )?;
            row.str("role", &channel.role)?;
            row.str("scale", channel.scale)?;
            row.int53("sign", i64::from(channel.sign))?;
            row.str("unit", channel.unit)
        })?;
    }
    Ok(())
}
fn authorization(out: &mut Object<'_>) -> Result<(), CanonError> {
    out.bool("execution_authorized", false)?;
    out.bool("hardware_safety_signoff", false)?;
    out.bool("sim_to_real_certified", false)
}

impl PolicyManifest {
    /// Capture an existing committed update. Untrained heads and mismatched
    /// trajectory prefixes cannot masquerade as trained exports.
    pub fn velocity(run: &Run, index: usize) -> Result<Self, Error> {
        let scenes = prefix(run, index)?;
        let ck = &run.checkpoints[index];
        let manifest = Self {
            cohort: run.plan.cohort,
            fit_output_bias: run.plan.fit_output_bias,
            addressed_noise: run.plan.addressed_noise || run.tying.tied(),
            hidden: run.plan.hidden as u32,
            seed: run.seed,
            setup: run.verified_setup(ck)?,
            episodes: ck.episodes,
            updates: u32::try_from(ck.work.updates).map_err(|_| INVALID)?,
            sigma: run.plan.sigma,
            tying: run.tying,
            slopes: run.plan.slopes,
            scenes,
            trajectory: ck.trajectory_id,
            model: ck.model_id,
        };
        manifest.check_model(&ck.model)?;
        Ok(manifest)
    }

    fn validate(&self) -> Result<(), Error> {
        if !(1..=1024).contains(&self.hidden)
            || !(1..=65_536).contains(&self.episodes)
            || self.updates == 0
            || !self.episodes.is_multiple_of(self.updates)
            || !(2..=4096).contains(&(self.episodes / self.updates))
            || !(self.episodes / self.updates).is_multiple_of(2)
            || !(self.sigma.is_finite() && self.sigma > 0.)
            || (self.cohort == Cohort::Symmetric
                && !(self.episodes / self.updates).is_multiple_of(4))
            || (self.tying.tied() && !self.addressed_noise)
        {
            return Err(INVALID);
        }
        Ok(())
    }

    /// Recompute the training action from the declared physical layout and
    /// world law. The cohort specifies a whole orbit at each prefix.
    pub(super) fn elements(&self) -> Result<Vec<usize>, Error> {
        let plan = Plan {
            cohort: self.cohort,
            hidden: self.hidden(),
            sigma: self.sigma,
            slopes: self.slopes,
            fit_output_bias: self.fit_output_bias,
            addressed_noise: self.addressed_noise,
            ..Plan::default()
        };
        Ok(velocity::preview(self.seed, self.tying, &plan)?
            .elements()
            .to_vec())
    }

    #[must_use]
    pub const fn cohort(&self) -> Cohort {
        self.cohort
    }
    #[must_use]
    pub const fn kind(&self) -> NetKind {
        self.tying.kind()
    }

    #[cfg(feature = "frontier-equivariant")]
    fn layout(&self) -> Result<equivariant::Architecture, Error> {
        let observed = velocity::observations(self.cohort).map_err(|_| INVALID)?;
        Ok(equivariant::velocity::shape(
            &observed,
            &velocity::action_law(self.sigma),
            self.hidden(),
            self.fit_output_bias,
        )?)
    }

    /// Derived from declared channels and group, never trusted metadata.
    #[cfg(feature = "frontier-equivariant")]
    pub fn representations(&self) -> Result<Option<equivariant::Manifest>, Error> {
        self.tying
            .tied()
            .then(|| self.layout().map(|layout| layout.manifest().clone()))
            .transpose()
    }

    pub(super) fn check_model(&self, model: &ActorCritic) -> Result<(), Error> {
        self.validate()?;
        for (net, outputs) in [(model.actor(), velocity::ACTIONS), (model.critic(), 1)] {
            if net.in_dim != velocity::INPUTS
                || net.hidden_dim != self.hidden()
                || net.out_dim != outputs
                || net.action_scale != 1.
                || net.bounded_output
                || (!self.fit_output_bias && net.b2.iter().any(|&b| b != 0.))
            {
                return Err(Error::Invalid("unsupported checkpoint network layout"));
            }
        }
        if self.model != velocity::model_id(model) {
            return Err(Error::Invalid(
                "checkpoint weights do not match the training snapshot",
            ));
        }
        #[cfg(feature = "frontier-equivariant")]
        if self.tying.tied() {
            equivariant::velocity::verify(&self.layout()?, model)?;
        }
        head_norm(model)?;
        Ok(())
    }
    #[must_use]
    pub const fn hidden(&self) -> usize {
        self.hidden as usize
    }
    #[must_use]
    pub const fn tying(&self) -> Tying {
        self.tying
    }
    #[must_use]
    pub const fn seed(&self) -> u64 {
        self.seed
    }
    #[must_use]
    pub const fn episodes(&self) -> u32 {
        self.episodes
    }
    #[must_use]
    pub const fn model_id(&self) -> Blake3 {
        self.model
    }

    pub fn canonical(&self) -> Result<String, Error> {
        self.validate()?;
        let profile = Channels::for_cohort(self.cohort);
        let elements = self.elements()?;
        #[cfg(feature = "frontier-equivariant")]
        let actions = self.representations()?;
        let mut inputs = CanonWriter::new();
        inputs
            .value()?
            .array(|out| channels(out, &profile.observations))?;
        let schema = hash_blob(inputs.finish()?.as_bytes()).to_hex();
        let mut writer = CanonWriter::new();
        writer.value()?.object(|o| {
            o.str("action_law", "latent-then-limit")?;
            o.object("authorization", authorization)?;
            o.array("channels", |out| channels(out, &profile.actions))?;
            o.object("discount", |d| {
                d.str("beta_per_s", "0.5025")?;
                d.str("kappa_per_s", "2.565")
            })?;
            o.object("group", |g| {
                #[cfg(feature = "frontier-equivariant")]
                if let Some(action) = &actions {
                    g.str("action_rep", &action.action.to_hex())?;
                    g.str("actor_rep", &action.actor.to_hex())?;
                    g.str("critic_rep", &action.critic.to_hex())?;
                }
                g.array("declared_aug", |elts| {
                    for &g in &elements {
                        elts.push_int53(g as i64)?;
                    }
                    Ok(())
                })?;
                g.array("elements_used", |elts| {
                    for &g in &elements {
                        if g == 0 || self.tying != Tying::None {
                            elts.push_int53(g as i64)?;
                        }
                    }
                    Ok(())
                })?;
                #[cfg(feature = "frontier-equivariant")]
                if let Some(action) = &actions {
                    g.int53("free_parameters", action.free_parameters as i64)?;
                }
                g.str("mech", "C2xC2")?;
                g.str(
                    "obs",
                    match elements.len() {
                        4 => "C2xC2",
                        2 => "C2",
                        _ => "identity",
                    },
                )?;
                g.str("tying", self.tying.as_str())
            })?;
            o.str("model_id", &self.model.to_hex())?;
            o.object("network", |n| {
                if !self.fit_output_bias {
                    n.bool("fit_output_bias", false)?;
                }
                n.str("kind", "mlp")?;
                n.bool("recurrent", false)?;
                n.array("widths", |widths| widths.push_int53(i64::from(self.hidden)))
            })?;
            o.object("observation_schema", |s| {
                s.str("actor", &schema)?;
                s.array("channels", |out| channels(out, &profile.observations))?;
                s.str("critic_only", &hash_blob(b"[]").to_hex())?;
                // Scale and offset are part of every channel descriptor.
                s.str("normalizer", &schema)
            })?;
            o.str("schema", "frob.policy/1")?;
            o.str("sigma", &self.sigma.to_string())?;
            o.object("trained_on", |t| {
                if self.addressed_noise {
                    t.bool("addressed_noise", true)?;
                }
                if self.cohort != Cohort::FrontLidar || self.tying.tied() {
                    t.str("cohort", self.cohort.name())?;
                }
                t.str("determinism", "D2")?;
                t.null("donor")?;
                t.int53("episodes", i64::from(self.episodes))?;
                t.str(
                    "randomization",
                    match self.slopes {
                        Slopes::Paired => "paired",
                        Slopes::LeftOnly => "left-only",
                    },
                )?;
                t.str("reset_mode", "explicit")?;
                t.str("scenes", &self.scenes.to_hex())?;
                t.u64str("seed", self.seed)?;
                t.str("setup", &self.setup.to_hex())?;
                t.str("task", "frob/planar-quad-velocity/1")?;
                t.str("tier", "batch-cpu")?;
                t.str("trajectory", &self.trajectory.to_hex())?;
                t.int53("updates", i64::from(self.updates))
            })
        })?;
        String::from_utf8(writer.finish()?.as_bytes().to_vec()).map_err(|_| INVALID)
    }

    pub fn parse_velocity(text: &str) -> Result<Self, Error> {
        let limits = Limits {
            max_bytes: 32 * 1024,
            ..Limits::default()
        };
        let data = admit(text.as_bytes(), &limits).map_err(|_| INVALID)?;
        let root = data.value();
        let run = field(root, "trained_on")?;
        let cohort = match run.get("cohort") {
            Some(name) => Cohort::named(name.as_str().ok_or(INVALID)?).ok_or(INVALID)?,
            None => Cohort::FrontLidar,
        };
        let fit_output_bias = field(root, "network")?
            .get("fit_output_bias")
            .map(|v| v.value.as_bool().ok_or(INVALID))
            .transpose()?
            .unwrap_or(true);
        let addressed_noise = run
            .get("addressed_noise")
            .map(|v| v.value.as_bool().ok_or(INVALID))
            .transpose()?
            .unwrap_or(false);
        let widths = field(field(root, "network")?, "widths")?
            .as_array()
            .ok_or(INVALID)?;
        let [width] = widths else { return Err(INVALID) };
        let manifest = Self {
            cohort,
            fit_output_bias,
            addressed_noise,
            hidden: width
                .as_int53()
                .ok()
                .and_then(|v| u32::try_from(v).ok())
                .ok_or(INVALID)?,
            seed: field(run, "seed")?.as_u64str().map_err(|_| INVALID)?,
            setup: digest(run, "setup")?,
            episodes: integer(run, "episodes")?,
            updates: integer(run, "updates")?,
            sigma: string(root, "sigma")?.parse().map_err(|_| INVALID)?,
            tying: string(field(root, "group")?, "tying")?.parse()?,
            slopes: match string(run, "randomization")? {
                "paired" => Slopes::Paired,
                "left-only" => Slopes::LeftOnly,
                _ => return Err(INVALID),
            },
            scenes: digest(run, "scenes")?,
            trajectory: digest(run, "trajectory")?,
            model: digest(root, "model_id")?,
        };
        if text != manifest.canonical()? {
            return Err(INVALID);
        }
        Ok(manifest)
    }
}
