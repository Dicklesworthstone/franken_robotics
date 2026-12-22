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

use frob_core::registry::toml::{self, Fields, Spanned, Table, Value};

use super::{Rational, digest};

/// The registry, as built into this crate.
pub const REGISTRY: &str = include_str!("../../../../registries/contact_profiles.toml");
/// Where [`REGISTRY`] lives in the repository.
pub const REGISTRY_PATH: &str = "registries/contact_profiles.toml";
/// Schema of [`REGISTRY`].
pub const SCHEMA: &str = "frob.contact-profiles/1";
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
    /// Why the profile is in the registry.
    pub note: String,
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
            if let Some(law) = row.failing_laws.iter().find(|l| self.law(l).is_none()) {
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
    fields
        .opt_array(key)
        .map_err(|e| e.to_string())?
        .unwrap_or_default()
        .iter()
        .map(|v| {
            v.value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("{key} holds strings only"))
        })
        .collect()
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
    let note = f
        .opt_str("note")
        .map_err(|e| within(e.to_string()))?
        .unwrap_or_default();
    Ok(ProfileRow {
        profile,
        failing_laws,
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
    }
}
