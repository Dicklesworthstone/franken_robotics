#![forbid(unsafe_code)]

//! The contact settings every run uses (RC2-12).
//!
//! A [`ContactProfile`] holds every setting of the contact solve that changes an answer. Profiles are
//! named in `registries/contact_profiles.toml`, which also names the default one. A scene applies its
//! profile over whatever the robot file says ([`super::scene::SceneOptions`]), and a run reports the
//! profile's name and [`ContactProfile::digest`].
//!
//! The settings an MJCF file gets when it names none are badly wrong. In the engine-truth battery
//! (`tests/engine_truth.rs`), a box sliding at 45 degrees goes 40 % too far and a tracked robot turns
//! at a seventh of its rate. The battery checks each profile against laws with closed forms, and the
//! registry lists the laws each profile fails.

use std::fmt;
use std::sync::OnceLock;

use frob_core::motor::step_parts;
use frob_core::registry::toml::{self, Fields, Spanned, Table, Value};

use super::{Rational, digest};

/// The registry, as built into this crate.
pub const REGISTRY: &str = include_str!("../../../../registries/contact_profiles.toml");
/// Where [`REGISTRY`] lives in the repository.
pub const REGISTRY_PATH: &str = "registries/contact_profiles.toml";
/// Schema of [`REGISTRY`].
pub const SCHEMA: &str = "frob.contact-profiles/1";
/// Step of [`ProfileRow::fine_failing_laws`].
pub const FINE_STEP: Rational = Rational::from_raw(1, 2000);
/// Domain tag of [`ContactProfile::digest`].
pub const DIGEST_TAG: &[u8] = b"frob.contact-profile/1\0";

/// Shape of the friction limit in the contact solve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FrictionCone {
    /// The same friction in every direction of sliding.
    Elliptic,
    /// Four flat sides; friction then depends on the direction of sliding.
    Pyramidal,
}

impl FrictionCone {
    /// The keyword MJCF uses.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Elliptic => "elliptic",
            Self::Pyramidal => "pyramidal",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        [Self::Elliptic, Self::Pyramidal]
            .into_iter()
            .find(|c| c.as_str() == s)
    }
}

/// Algorithm that solves for the contact forces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContactSolver {
    /// Primal Newton method (MJCF `Newton`, the MJCF default).
    Newton,
    /// Projected Gauss-Seidel on the dual problem (MJCF `PGS`).
    Pgs,
    /// Primal conjugate gradient (MJCF `CG`).
    Cg,
}

impl ContactSolver {
    /// The keyword MJCF uses.
    #[must_use]
    pub const fn as_mjcf(self) -> &'static str {
        match self {
            Self::Newton => "Newton",
            Self::Pgs => "PGS",
            Self::Cg => "CG",
        }
    }

    /// The keyword the registry uses.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Newton => "newton",
            Self::Pgs => "pgs",
            Self::Cg => "cg",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        [Self::Newton, Self::Pgs, Self::Cg]
            .into_iter()
            .find(|c| c.as_str() == s)
    }
}

/// Every setting of the contact solve that changes an answer.
#[derive(Debug, Clone, PartialEq)]
pub struct ContactProfile {
    pub name: String,
    pub cone: FrictionCone,
    pub solver: ContactSolver,
    /// Most solver iterations per step.
    pub iterations: u32,
    /// Relative tolerance at which the solver stops.
    pub tolerance: f64,
    /// Ratio of frictional to normal constraint impedance. Above 1, sticking contacts creep less.
    pub impratio: f64,
    /// Extra passes that remove slip from sticking contacts; 0 turns them off.
    pub noslip_iterations: u32,
    /// Time constant of the soft contact, damping ratio 1. Replaces every contact `solref` of a file.
    pub contact_timeconst_s: f64,
    /// Step length of a run.
    pub step: Rational,
    /// Smallest radius a fixed edge that a wheel can meet may have. A sharp edge gives the wheel the
    /// normal of the face above it, so the wheel climbs at any friction.
    pub min_edge_radius_m: f64,
}

impl ContactProfile {
    /// The default profile of the registry.
    #[must_use]
    pub fn default_profile() -> Self {
        ContactProfiles::builtin().default_row().profile.clone()
    }

    /// A profile of the registry by name.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        ContactProfiles::builtin()
            .get(name)
            .map(|row| row.profile.clone())
    }

    /// Step length in seconds.
    #[must_use]
    pub fn step_s(&self) -> f64 {
        self.step.num() as f64 / self.step.den() as f64
    }

    /// The step of a run that allows none longer than `longest_s`: that of this profile, cut into equal parts (RC2-16).
    #[must_use]
    pub fn step_within(&self, longest_s: f64) -> Rational {
        let parts = step_parts(self.step_s(), longest_s);
        Rational::from_raw(self.step.num(), self.step.den() * u64::from(parts))
    }

    /// BLAKE3 of every field, as 64 hex digits. Decimals enter as their bits, the step as a reduced
    /// fraction, so two spellings of one setting give one digest.
    #[must_use]
    pub fn digest(&self) -> String {
        let mut bytes = DIGEST_TAG.to_vec();
        for (key, value) in self.fields() {
            bytes.extend_from_slice(key.as_bytes());
            bytes.push(b'=');
            bytes.extend_from_slice(value.as_bytes());
            bytes.push(b'\n');
        }
        digest::blake3_hex(&bytes)
    }

    /// Every field as `(key, canonical value)`, in a fixed order.
    fn fields(&self) -> [(&'static str, String); 10] {
        let bits = |x: f64| format!("{:016x}", x.to_bits());
        let (num, den) = reduced(self.step);
        [
            ("name", self.name.clone()),
            ("cone", self.cone.as_str().to_owned()),
            ("solver", self.solver.as_str().to_owned()),
            ("iterations", self.iterations.to_string()),
            ("tolerance", bits(self.tolerance)),
            ("impratio", bits(self.impratio)),
            ("noslip_iterations", self.noslip_iterations.to_string()),
            ("contact_timeconst_s", bits(self.contact_timeconst_s)),
            ("step", format!("{num}/{den}")),
            ("min_edge_radius_m", bits(self.min_edge_radius_m)),
        ]
    }

    /// Every number in range. The soft contact must last at least two steps, or the solve
    /// overshoots (the engine would silently stretch it).
    pub fn check(&self) -> Result<(), String> {
        let name = &self.name;
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(format!(
                "profile name `{name}` must be letters, digits and dashes"
            ));
        }
        let positive = [
            ("tolerance", self.tolerance, false),
            ("impratio", self.impratio, true),
            ("contact_timeconst_s", self.contact_timeconst_s, true),
            ("min_edge_radius_m", self.min_edge_radius_m, false),
        ];
        for (field, value, strict) in positive {
            if !value.is_finite() || value < 0.0 || (strict && value == 0.0) {
                let need = if strict { "> 0" } else { ">= 0" };
                return Err(format!(
                    "profile `{name}`: {field} must be finite and {need}, got {value}"
                ));
            }
        }
        if self.iterations == 0 {
            return Err(format!("profile `{name}`: iterations must be at least 1"));
        }
        if self.step.to_f64().is_none() {
            return Err(format!(
                "profile `{name}`: step must be a positive fraction"
            ));
        }
        if self.contact_timeconst_s < 2.0 * self.step_s() {
            return Err(format!(
                "profile `{name}`: contact_timeconst_s {} is shorter than two steps of {} s",
                self.contact_timeconst_s,
                self.step_s()
            ));
        }
        Ok(())
    }
}

impl fmt::Display for ContactProfile {
    /// `name (digest prefix)`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.name, &self.digest()[..12])
    }
}

fn reduced(r: Rational) -> (u64, u64) {
    let (mut a, mut b) = (r.num(), r.den());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let g = a.max(1);
    (r.num() / g, r.den() / g)
}

/// One profile of the registry, with what the battery found.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileRow {
    pub profile: ContactProfile,
    /// Laws of the battery this profile fails at its own step.
    pub failing_laws: Vec<String>,
    /// Laws it fails at [`FINE_STEP`], where a robot with motors runs (RC2-16). `None` when nobody measured them.
    pub fine_failing_laws: Option<Vec<String>>,
    /// Open defects of the profile that no law of the battery fails on, each naming its Bead. A verb
    /// that runs under the profile prints them in its answer.
    pub defects: Vec<String>,
    /// Why the profile is in the registry.
    pub note: String,
}

impl ProfileRow {
    /// The laws that this profile fails in steps of `step`, and the step at which they were measured.
    fn laws_at(&self, step: Rational) -> (&[String], Rational) {
        let own = self.profile.step;
        let at = |s: Rational| u128::from(s.num()) * u128::from(FINE_STEP.den());
        let fine = at(step) <= u128::from(FINE_STEP.num()) * u128::from(step.den());
        match &self.fine_failing_laws {
            Some(laws) if step != own && fine => (laws, FINE_STEP),
            _ => (&self.failing_laws, own),
        }
    }

    /// What an answer has to say about a run with steps of `step`: the laws that the profile fails there, and its open
    /// defects. Where the laws were not measured at this step, the last defect says so.
    #[must_use]
    pub fn known_at(&self, step: Rational) -> (&[String], Vec<String>) {
        let (laws, measured) = self.laws_at(step);
        let mut defects = self.defects.clone();
        if step != measured {
            let [measured, step] = [measured, step].map(|s| format!("{}/{} s", s.num(), s.den()));
            defects.push(format!(
                "the laws were measured with steps of {measured}, and this run has steps of {step}"
            ));
        }
        (laws, defects)
    }

    /// The first of `needs` that this profile fails at its own step, in the order of `needs`.
    #[must_use]
    pub fn first_failed<'a>(&self, needs: &[&'a str]) -> Option<&'a str> {
        self.first_failed_at(self.profile.step, needs)
    }

    /// The same for a run with steps of `step`.
    #[must_use]
    pub fn first_failed_at<'a>(&self, step: Rational, needs: &[&'a str]) -> Option<&'a str> {
        let (failing, _) = self.laws_at(step);
        needs
            .iter()
            .copied()
            .find(|law| failing.iter().any(|f| f == law))
    }
}

/// Why [`ContactProfiles::choose`] or [`ContactProfiles::require`] chose no profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoProfile {
    /// A verb named a law that is not in the registry.
    UnknownLaw(String),
    /// A profile was named that is not in the registry.
    UnknownProfile(String),
    /// The named profile fails a law the verb needs. `passing` is the profile the verb would choose.
    FailsLaw {
        profile: String,
        law: String,
        passing: Option<String>,
    },
    /// No profile of the registry's order passes every law the verb needs.
    NonePasses { needs: Vec<String> },
}

impl fmt::Display for NoProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownLaw(law) => write!(f, "`{law}` is not a law of {REGISTRY_PATH}"),
            Self::UnknownProfile(name) => {
                write!(f, "`{name}` is not a contact profile of {REGISTRY_PATH}")
            }
            Self::FailsLaw {
                profile,
                law,
                passing,
            } => {
                write!(f, "contact profile `{profile}` fails the law `{law}`")?;
                match passing {
                    Some(p) => write!(f, "; `{p}` passes every law this answer needs"),
                    None => write!(f, "; no profile of the registry passes every law needed"),
                }
            }
            Self::NonePasses { needs } => write!(
                f,
                "no contact profile in the order of {REGISTRY_PATH} passes all of {}",
                needs.join(", ")
            ),
        }
    }
}

/// One law of the battery: how far a measurement may be from its closed form.
#[derive(Debug, Clone, PartialEq)]
pub struct LawRow {
    pub id: String,
    /// Largest accepted difference, in `unit`. `%` means relative to the expected value.
    pub allowance: f64,
    pub unit: String,
    /// Required for an allowance wider than the Bead's limits (2 %, 3 mm for a lip, 5 % for spin).
    pub reason: String,
}

/// The whole registry.
#[derive(Debug, Clone, PartialEq)]
pub struct ContactProfiles {
    pub default: String,
    /// The profiles a verb that names laws may run under, in the order it tries them. Written in the
    /// registry, so that two hosts choose the same profile; without it, the default alone.
    pub order: Vec<String>,
    pub profiles: Vec<ProfileRow>,
    pub laws: Vec<LawRow>,
}

impl ContactProfiles {
    /// The registry built into this crate. It is parsed once; its tests keep it parseable.
    #[must_use]
    pub fn builtin() -> &'static Self {
        static PARSED: OnceLock<ContactProfiles> = OnceLock::new();
        PARSED.get_or_init(|| {
            Self::parse(REGISTRY.as_bytes())
                .unwrap_or_else(|e| panic!("{REGISTRY_PATH} as built into frob-fsim: {e}"))
        })
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&ProfileRow> {
        self.profiles.iter().find(|r| r.profile.name == name)
    }

    #[must_use]
    pub fn law(&self, id: &str) -> Option<&LawRow> {
        self.laws.iter().find(|l| l.id == id)
    }

    /// The row [`Self::default`] names; [`Self::parse`] guarantees it exists.
    #[must_use]
    pub fn default_row(&self) -> &ProfileRow {
        self.get(&self.default)
            .expect("parse checks that the default profile exists")
    }

    fn known_laws(&self, needs: &[&str]) -> Result<(), NoProfile> {
        match needs.iter().find(|law| self.law(law).is_none()) {
            Some(law) => Err(NoProfile::UnknownLaw((*law).to_owned())),
            None => Ok(()),
        }
    }

    /// The profile a verb runs under when its answer depends on the laws `needs` and the caller named
    /// none: the default for no laws, else the first profile of [`Self::order`] that fails none of
    /// them.
    pub fn choose(&self, needs: &[&str]) -> Result<&ProfileRow, NoProfile> {
        self.choose_within(needs, f64::INFINITY)
    }

    fn choose_within(&self, needs: &[&str], longest_s: f64) -> Result<&ProfileRow, NoProfile> {
        self.known_laws(needs)?;
        if needs.is_empty() {
            return Ok(self.default_row());
        }
        self.order
            .iter()
            .filter_map(|name| self.get(name))
            .find(|row| {
                let step = row.profile.step_within(longest_s);
                row.first_failed_at(step, needs).is_none()
            })
            .ok_or_else(|| NoProfile::NonePasses {
                needs: needs.iter().map(|l| (*l).to_owned()).collect(),
            })
    }

    /// The profile `name`, refused when it fails one of `needs`; the refusal names the law and the
    /// profile [`Self::choose`] would take instead.
    pub fn require(&self, name: &str, needs: &[&str]) -> Result<&ProfileRow, NoProfile> {
        self.require_within(name, needs, f64::INFINITY)
    }

    fn require_within(
        &self,
        name: &str,
        needs: &[&str],
        longest_s: f64,
    ) -> Result<&ProfileRow, NoProfile> {
        self.known_laws(needs)?;
        let row = self
            .get(name)
            .ok_or_else(|| NoProfile::UnknownProfile(name.to_owned()))?;
        match row.first_failed_at(row.profile.step_within(longest_s), needs) {
            None => Ok(row),
            Some(law) => Err(NoProfile::FailsLaw {
                profile: name.to_owned(),
                law: law.to_owned(),
                passing: self
                    .choose_within(needs, longest_s)
                    .ok()
                    .map(|r| r.profile.name.clone()),
            }),
        }
    }

    /// The profile of a request: [`Self::require`] for the one the caller named (`--contact-profile`),
    /// else [`Self::choose`].
    pub fn resolve(&self, named: Option<&str>, needs: &[&str]) -> Result<&ProfileRow, NoProfile> {
        self.resolve_within(named, needs, f64::INFINITY)
    }

    /// The same for a run that allows no step longer than `longest_s`. A profile may pass a law at its own step and fail it
    /// at the step of such a run.
    pub fn resolve_within(
        &self,
        named: Option<&str>,
        needs: &[&str],
        longest_s: f64,
    ) -> Result<&ProfileRow, NoProfile> {
        match named {
            Some(name) => self.require_within(name, needs, longest_s),
            None => self.choose_within(needs, longest_s),
        }
    }

    /// Read a registry and check it: known schema, every profile in range, unique names, a default
    /// that exists, and failing laws that are laws of the registry.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let table = toml::parse(bytes).map_err(|e| e.with_path(REGISTRY_PATH))?;
        let registry = with_fields(Fields::new(table, "contact_profiles"), |top| {
            let schema = top.require_str("schema").map_err(|e| e.to_string())?;
            if schema != SCHEMA {
                return Err(format!("schema is `{schema}`, expected `{SCHEMA}`"));
            }
            let default = top.require_str("default").map_err(|e| e.to_string())?;
            let order = Some(strings(top, "order")?)
                .filter(|o| !o.is_empty())
                .unwrap_or_else(|| vec![default.clone()]);
            let profiles = top
                .require_array("profile")
                .map_err(|e| e.to_string())?
                .iter()
                .map(read_profile)
                .collect::<Result<Vec<_>, _>>()?;
            let laws = top
                .opt_array("law")
                .map_err(|e| e.to_string())?
                .unwrap_or_default()
                .iter()
                .map(read_law)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Self {
                default,
                order,
                profiles,
                laws,
            })
        })?;
        registry.check()?;
        Ok(registry)
    }

    fn check(&self) -> Result<(), String> {
        let mut names = std::collections::BTreeSet::new();
        for row in &self.profiles {
            row.profile.check()?;
            if !names.insert(row.profile.name.as_str()) {
                return Err(format!("profile `{}` is named twice", row.profile.name));
            }
            let mut failing = row
                .failing_laws
                .iter()
                .chain(row.fine_failing_laws.iter().flatten());
            if let Some(law) = failing.find(|l| self.law(l).is_none()) {
                return Err(format!(
                    "profile `{}` fails `{law}`, which is not a law of the registry",
                    row.profile.name
                ));
            }
        }
        if self.get(&self.default).is_none() {
            return Err(format!(
                "the default profile `{}` is not in the registry",
                self.default
            ));
        }
        let mut ordered = std::collections::BTreeSet::new();
        for name in &self.order {
            if self.get(name).is_none() {
                return Err(format!("`order` names `{name}`, which is not a profile"));
            }
            if !ordered.insert(name.as_str()) {
                return Err(format!("`order` names `{name}` twice"));
            }
        }
        let mut ids = std::collections::BTreeSet::new();
        for law in &self.laws {
            if !ids.insert(law.id.as_str()) {
                return Err(format!("law `{}` is listed twice", law.id));
            }
            if !(law.allowance.is_finite() && law.allowance >= 0.0) {
                return Err(format!(
                    "law `{}`: allowance must be finite and >= 0",
                    law.id
                ));
            }
            let limit = match (law.unit.as_str(), law.id.as_str()) {
                ("%", id) if id.starts_with("spin.") => Some(5.0),
                ("%", _) => Some(2.0),
                ("mm", id) if id.starts_with("lip.") => Some(3.0),
                _ => None,
            };
            if limit.is_some_and(|l| law.allowance > l) && law.reason.trim().is_empty() {
                return Err(format!(
                    "law `{}` allows {} {} without a reason",
                    law.id, law.allowance, law.unit
                ));
            }
        }
        Ok(())
    }
}

/// Read one table with `read`, then refuse keys it left unread. A table that fails to read is
/// marked failed, as [`Fields`] requires of every table it does not finish.
fn with_fields<T>(
    mut fields: Fields,
    read: impl FnOnce(&mut Fields) -> Result<T, String>,
) -> Result<T, String> {
    match read(&mut fields) {
        Ok(value) => fields.finish().map(|()| value).map_err(|e| e.to_string()),
        Err(e) => Err(fields.fail(e)),
    }
}

fn table_of<'a>(item: &'a Spanned<Value>, what: &str) -> Result<&'a Table, String> {
    match &item.value {
        Value::Table(t) => Ok(t),
        other => Err(format!(
            "each {what} must be a table, got {}",
            other.type_name()
        )),
    }
}

fn decimal(fields: &mut Fields, key: &str) -> Result<f64, String> {
    let text = fields.require_str(key).map_err(|e| e.to_string())?;
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("{key} = \"{text}\" is not a finite decimal"))
}

fn count(fields: &mut Fields, key: &str) -> Result<u32, String> {
    let n = fields.require_int(key).map_err(|e| e.to_string())?;
    u32::try_from(n).map_err(|_| format!("{key} = {n} is out of range"))
}

fn strings(fields: &mut Fields, key: &str) -> Result<Vec<String>, String> {
    Ok(some_strings(fields, key)?.unwrap_or_default())
}

fn some_strings(fields: &mut Fields, key: &str) -> Result<Option<Vec<String>>, String> {
    let Some(array) = fields.opt_array(key).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let strings = array.iter().map(|v| {
        let text = v.value.as_str().map(str::to_owned);
        text.ok_or_else(|| format!("{key} holds strings only"))
    });
    strings.collect::<Result<_, _>>().map(Some)
}

/// `"1/500"` or `"0.002"` is not accepted: the step is an exact fraction.
fn rational(text: &str) -> Option<Rational> {
    let (num, den) = text.split_once('/')?;
    Rational::new(num.trim().parse().ok()?, den.trim().parse().ok()?)
}

fn read_profile(item: &Spanned<Value>) -> Result<ProfileRow, String> {
    let fields = Fields::new(table_of(item, "profile")?.clone(), "profile");
    with_fields(fields, profile_fields)
}

fn profile_fields(f: &mut Fields) -> Result<ProfileRow, String> {
    let name = f.require_str("name").map_err(|e| e.to_string())?;
    let within = |e: String| format!("profile `{name}`: {e}");
    let cone = f.require_str("cone").map_err(|e| e.to_string())?;
    let solver = f.require_str("solver").map_err(|e| e.to_string())?;
    let step = f.require_str("step").map_err(|e| e.to_string())?;
    let profile = ContactProfile {
        cone: FrictionCone::parse(&cone)
            .ok_or_else(|| within(format!("cone `{cone}` is not elliptic or pyramidal")))?,
        solver: ContactSolver::parse(&solver)
            .ok_or_else(|| within(format!("solver `{solver}` is not newton, pgs or cg")))?,
        iterations: count(f, "iterations").map_err(within)?,
        tolerance: decimal(f, "tolerance").map_err(within)?,
        impratio: decimal(f, "impratio").map_err(within)?,
        noslip_iterations: count(f, "noslip_iterations").map_err(within)?,
        contact_timeconst_s: decimal(f, "contact_timeconst_s").map_err(within)?,
        step: rational(&step)
            .ok_or_else(|| within(format!("step `{step}` is not a fraction like \"1/500\"")))?,
        min_edge_radius_m: decimal(f, "min_edge_radius_m").map_err(within)?,
        name: name.clone(),
    };
    let failing_laws = strings(f, "failing_laws").map_err(within)?;
    let fine_failing_laws = some_strings(f, "fine_failing_laws").map_err(within)?;
    let defects = strings(f, "defects").map_err(within)?;
    let note = f
        .opt_str("note")
        .map_err(|e| within(e.to_string()))?
        .unwrap_or_default();
    Ok(ProfileRow {
        profile,
        failing_laws,
        fine_failing_laws,
        defects,
        note,
    })
}

fn read_law(item: &Spanned<Value>) -> Result<LawRow, String> {
    let fields = Fields::new(table_of(item, "law")?.clone(), "law");
    with_fields(fields, law_fields)
}

fn law_fields(f: &mut Fields) -> Result<LawRow, String> {
    let id = f.require_str("id").map_err(|e| e.to_string())?;
    let within = |e: String| format!("law `{id}`: {e}");
    let allowance = decimal(f, "allowance").map_err(within)?;
    let unit = f.require_str("unit").map_err(|e| within(e.to_string()))?;
    let reason = f
        .opt_str("reason")
        .map_err(|e| within(e.to_string()))?
        .unwrap_or_default();
    Ok(LawRow {
        id,
        allowance,
        unit,
        reason,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ContactProfile {
        ContactProfile {
            name: "sample".to_owned(),
            cone: FrictionCone::Elliptic,
            solver: ContactSolver::Pgs,
            iterations: 100,
            tolerance: 1e-8,
            impratio: 1.0,
            noslip_iterations: 20,
            contact_timeconst_s: 0.02,
            step: Rational::ONE_OVER_480,
            min_edge_radius_m: 0.002,
        }
    }

    #[test]
    fn every_field_changes_the_digest() {
        let base = sample();
        let d = base.digest();
        let changed: Vec<ContactProfile> = vec![
            ContactProfile {
                name: "other".to_owned(),
                ..base.clone()
            },
            ContactProfile {
                cone: FrictionCone::Pyramidal,
                ..base.clone()
            },
            ContactProfile {
                solver: ContactSolver::Newton,
                ..base.clone()
            },
            ContactProfile {
                iterations: 101,
                ..base.clone()
            },
            ContactProfile {
                tolerance: 1e-9,
                ..base.clone()
            },
            ContactProfile {
                impratio: 100.0,
                ..base.clone()
            },
            ContactProfile {
                noslip_iterations: 0,
                ..base.clone()
            },
            ContactProfile {
                contact_timeconst_s: 0.01,
                ..base.clone()
            },
            ContactProfile {
                step: Rational::from_raw(1, 1000),
                ..base.clone()
            },
            ContactProfile {
                min_edge_radius_m: 0.0,
                ..base.clone()
            },
        ];
        assert_eq!(changed.len(), base.fields().len(), "one change per field");
        let mut seen = std::collections::BTreeSet::from([d.clone()]);
        for p in &changed {
            assert!(seen.insert(p.digest()), "{p:?} leaves the digest at {d}");
        }
    }

    #[test]
    fn one_step_written_two_ways_has_one_digest() {
        let a = sample();
        let b = ContactProfile {
            step: Rational::from_raw(2, 960),
            ..sample()
        };
        assert_eq!(a.digest(), b.digest());
        assert_eq!(a.digest().len(), 64);
    }

    #[test]
    fn the_built_in_registry_parses_and_its_default_is_in_range() {
        let r = ContactProfiles::builtin();
        let d = ContactProfile::default_profile();
        assert_eq!(d.name, r.default);
        d.check().unwrap();
        assert!(ContactProfile::named("no-such-profile").is_none());
    }

    fn registry(profile: &str, law: &str) -> String {
        format!(
            "schema = \"{SCHEMA}\"\ndefault = \"p\"\n\n[[profile]]\nname = \"p\"\ncone = \"elliptic\"\n\
             solver = \"pgs\"\niterations = 100\ntolerance = \"1e-8\"\nimpratio = \"1\"\n\
             noslip_iterations = 20\ncontact_timeconst_s = \"0.02\"\nstep = \"1/500\"\n\
             min_edge_radius_m = \"0.002\"\n{profile}\n\n[[law]]\nid = \"free-fall\"\n{law}\n"
        )
    }

    #[test]
    fn a_registry_is_checked_before_it_is_used() {
        let ok = registry("failing_laws = []", "allowance = \"0.5\"\nunit = \"%\"");
        let r = ContactProfiles::parse(ok.as_bytes()).unwrap();
        assert_eq!(r.default_row().profile.step, Rational::from_raw(1, 500));
        let refused = |text: String, needle: &str| {
            let e = ContactProfiles::parse(text.as_bytes()).unwrap_err();
            assert!(e.contains(needle), "`{needle}` not in: {e}");
        };
        refused(
            registry(
                "failing_laws = [\"no-such-law\"]",
                "allowance = \"1\"\nunit = \"%\"",
            ),
            "no-such-law",
        );
        refused(
            registry("", "allowance = \"3\"\nunit = \"%\""),
            "without a reason",
        );
        refused(
            ok.replace("step = \"1/500\"", "step = \"0.002\""),
            "is not a fraction",
        );
        refused(
            ok.replace(
                "contact_timeconst_s = \"0.02\"",
                "contact_timeconst_s = \"0.003\"",
            ),
            "shorter than two steps",
        );
        refused(ok.replace("default = \"p\"", "default = \"q\""), "`q`");
        refused(
            ok.replace("cone = \"elliptic\"", "cone = \"round\""),
            "round",
        );
        refused(
            ok.replace("impratio = \"1\"", "impratio = \"0\""),
            "impratio",
        );
        refused(
            ok.replace("default = \"p\"", "default = \"p\"\norder = [\"p\", \"q\"]"),
            "`order` names `q`",
        );
        refused(
            ok.replace("default = \"p\"", "default = \"p\"\norder = [\"p\", \"p\"]"),
            "twice",
        );
    }

    #[test]
    fn an_answer_names_the_laws_of_the_step_it_ran_at() {
        let step = |den| Rational::new(1, den).unwrap();
        let law = "allowance = \"0.5\"\nunit = \"%\"";
        let read = |more: &str| {
            let r = ContactProfiles::parse(registry(more, law).as_bytes()).unwrap();
            r.default_row().clone()
        };
        let both =
            read("failing_laws = []\nfine_failing_laws = [\"free-fall\"]\ndefects = [\"d\"]");
        assert_eq!(both.known_at(step(500)), (&[][..], vec!["d".into()]));
        let fine = &["free-fall".to_owned()][..];
        assert_eq!(both.known_at(step(2000)), (fine, vec!["d".into()]));
        let (laws, defects) = both.known_at(step(4000));
        assert_eq!((laws, defects.len()), (fine, 2));
        assert!(defects[1].contains("1/2000 s, and this run has steps of 1/4000 s"));

        let one = read("failing_laws = [\"free-fall\"]");
        let (laws, defects) = one.known_at(step(2000));
        assert_eq!(laws, fine);
        assert!(defects[0].contains("1/500 s, and"), "{defects:?}");
        let e = ContactProfiles::parse(registry("fine_failing_laws = [\"x\"]", law).as_bytes());
        assert!(e.unwrap_err().contains("`x`"));
        for row in &ContactProfiles::builtin().profiles {
            assert!(row.fine_failing_laws.is_some(), "{}", row.profile.name);
        }
    }

    #[test]
    fn a_profile_has_to_pass_at_the_step_of_the_run() {
        let r = ContactProfiles::builtin();
        let lips = ["lip.front-0.4", "lip.front-0.7", "lip.front-1.0"];
        let named = |name: Option<&str>, longest_s: f64| {
            let row = r.resolve_within(name, &lips, longest_s);
            row.map(|row| row.profile.name.as_str())
        };
        let (soft, stiff) = ("round-pgs-noslip", "round-pgs-noslip-stiff");
        assert_eq!(named(None, f64::INFINITY), Ok(stiff));
        assert_eq!(named(None, 0.002), Ok(stiff), "its own step");
        assert_eq!(named(None, 0.0005), Ok(soft));
        assert_eq!(named(Some(soft), 0.0005), Ok(soft));
        assert_eq!(
            named(Some(stiff), 0.0005),
            Err(NoProfile::FailsLaw {
                profile: stiff.into(),
                law: "lip.front-1.0".into(),
                passing: Some(soft.into()),
            })
        );
        let row = r.get(stiff).unwrap();
        assert_eq!(row.profile.step_within(0.0005), FINE_STEP);
        // Between its own step and the fine one the list of its own step holds, and the answer says so.
        let (laws, defects) = row.known_at(Rational::new(1, 1000).unwrap());
        assert!(laws.is_empty());
        assert!(defects.last().unwrap().contains("1/500 s, and this run"));
    }

    /// p (the default) fails a, q fails b, r fails c, and s fails nothing but is not in the order.
    fn four() -> ContactProfiles {
        let row = |name: &str, fails: &str| {
            format!(
                "[[profile]]\nname = \"{name}\"\ncone = \"elliptic\"\nsolver = \"pgs\"\niterations = 100\n\
                 tolerance = \"1e-8\"\nimpratio = \"1\"\nnoslip_iterations = 20\n\
                 contact_timeconst_s = \"0.02\"\nstep = \"1/500\"\nmin_edge_radius_m = \"0.002\"\n\
                 failing_laws = [{fails}]\n\n"
            )
        };
        let law = |id: &str| format!("[[law]]\nid = \"{id}\"\nallowance = \"1\"\nunit = \"%\"\n\n");
        let text = format!(
            "schema = \"{SCHEMA}\"\ndefault = \"p\"\norder = [\"p\", \"q\", \"r\"]\n\n{}{}{}{}{}{}{}",
            row("p", "\"a\""),
            row("q", "\"b\""),
            row("r", "\"c\""),
            row("s", ""),
            law("a"),
            law("b"),
            law("c"),
        );
        ContactProfiles::parse(text.as_bytes()).unwrap()
    }

    #[test]
    fn a_verb_runs_under_the_first_profile_of_the_order_that_passes_its_laws() {
        let r = four();
        let chosen = |needs: &[&str]| r.choose(needs).map(|row| row.profile.name.as_str());
        assert_eq!(chosen(&[]), Ok("p"), "no laws: the default");
        assert_eq!(chosen(&["b"]), Ok("p"), "the default passes b");
        assert_eq!(chosen(&["a"]), Ok("q"));
        assert_eq!(chosen(&["a", "b"]), Ok("r"));
        assert_eq!(
            chosen(&["a", "b", "c"]),
            Err(NoProfile::NonePasses {
                needs: vec!["a".into(), "b".into(), "c".into()]
            }),
            "s passes all three but is not in the order",
        );
        assert_eq!(chosen(&["z"]), Err(NoProfile::UnknownLaw("z".into())));
    }

    #[test]
    fn a_named_profile_that_fails_a_needed_law_is_refused_with_one_that_passes() {
        let r = four();
        let named = |name: &str, needs: &[&str]| {
            r.require(name, needs).map(|row| row.profile.name.as_str())
        };
        let refusal = named("p", &["b", "a"]).unwrap_err();
        assert_eq!(
            refusal,
            NoProfile::FailsLaw {
                profile: "p".into(),
                law: "a".into(),
                passing: Some("r".into()),
            },
            "q fails b, so r is the first of the order that passes both"
        );
        let text = refusal.to_string();
        assert!(text.contains("`a`") && text.contains("`r`"), "{text}");
        assert_eq!(
            named("p", &["a"]).unwrap_err(),
            NoProfile::FailsLaw {
                profile: "p".into(),
                law: "a".into(),
                passing: Some("q".into()),
            }
        );
        assert_eq!(named("p", &["b"]), Ok("p"));
        assert_eq!(named("s", &["a", "b", "c"]), Ok("s"), "named, s may run");
        assert_eq!(
            named("r", &["a", "b", "c"]),
            Err(NoProfile::FailsLaw {
                profile: "r".into(),
                law: "c".into(),
                passing: None,
            })
        );
        assert_eq!(named("t", &[]), Err(NoProfile::UnknownProfile("t".into())));
        assert_eq!(named("p", &["z"]), Err(NoProfile::UnknownLaw("z".into())));
    }

    // `sill` exists only with the `referee` feature; the rest of this module does not need it.
    #[cfg(feature = "referee")]
    #[test]
    fn a_request_takes_the_named_profile_or_else_the_chosen_one() {
        let r = four();
        let resolved = |named: Option<&str>, needs: &[&str]| {
            r.resolve(named, needs).map(|row| row.profile.name.as_str())
        };
        assert_eq!(
            resolved(None, &["a"]),
            Ok("q"),
            "unnamed: chosen by the laws"
        );
        assert_eq!(
            resolved(None, &[]),
            Ok("p"),
            "unnamed, no laws: the default"
        );
        assert_eq!(resolved(Some("s"), &["a"]), Ok("s"), "named and passing");
        assert_eq!(resolved(Some("s"), &[]), Ok("s"), "named, no laws");
        assert_eq!(
            resolved(Some("p"), &["a"]),
            Err(NoProfile::FailsLaw {
                profile: "p".into(),
                law: "a".into(),
                passing: Some("q".into()),
            }),
            "named and failing: refused, not replaced by the chosen one"
        );
    }

    // `sill` exists only with the `referee` feature; the rest of this module does not need it.
    #[cfg(feature = "referee")]
    #[test]
    fn a_profile_of_the_order_passes_the_sill_laws() {
        let r = ContactProfiles::builtin();
        let row = r
            .choose(&super::super::sill::LAWS)
            .unwrap_or_else(|e| panic!("the sill task could not run: {e}"));
        assert!(row.first_failed(&super::super::sill::LAWS).is_none());
    }

    #[test]
    fn the_built_in_choice_skips_exactly_the_profiles_that_fail_the_law() {
        let r = ContactProfiles::builtin();
        assert_eq!(
            r.order.first(),
            Some(&r.default),
            "the order starts at the default"
        );
        for law in &r.laws {
            let needs = [law.id.as_str()];
            let Ok(row) = r.choose(&needs) else {
                assert!(
                    r.order
                        .iter()
                        .all(|n| r.get(n).unwrap().first_failed(&needs).is_some()),
                    "`{}` is passed by a profile of the order, yet none was chosen",
                    law.id
                );
                continue;
            };
            assert!(
                row.first_failed(&needs).is_none(),
                "{} fails {}",
                row.profile.name,
                law.id
            );
            for earlier in r.order.iter().take_while(|n| **n != row.profile.name) {
                assert!(
                    r.get(earlier).unwrap().first_failed(&needs).is_some(),
                    "`{earlier}` passes `{}` and comes before `{}`",
                    law.id,
                    row.profile.name
                );
            }
        }
    }
}
