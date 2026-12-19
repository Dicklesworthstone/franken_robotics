#![deny(unsafe_code)]

//! Reflex hand-fixture pack loader, schema validator, and independent exact-arithmetic
//! evaluators (`N22c-04`, §22.16, §22.20–§22.25, Appendix M.21).
//!
//! Pure function of input bytes (determinism class D0), zero `unsafe`, prints nothing to
//! stdout/stderr (rule L-7).
//!
//! Files live under `assets/fixtures/reflex/*.toml` with schema
//! `frob.reflex.handfixture/1` (distinct from `N24b-03`'s run manifest schema
//! `frob.fixture/1`, which this loader refuses explicitly by schema name).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use frob_cert::bigint::BigInt;
use frob_cert::rational::Rational;
use frob_core::registry::toml::{self, Fields, Table, Value};
use frob_core::testkit::registry::Counterexamples;

use crate::gates_v0::GateRegistry;
use crate::tiers::{Milestone, Site, Tier};

/// Schema identifier for a Reflex hand-fixture file (`N22c-04`, DESIGN).
pub const REFLEX_HANDFIXTURE_SCHEMA: &str = "frob.reflex.handfixture/1";

/// Run-manifest schema identifier (`N24b-03`), explicitly rejected by this loader.
pub const RUN_FIXTURE_SCHEMA: &str = "frob.fixture/1";

/// Default repo-relative directory holding the 16 primary + 8 late Reflex hand fixtures.
pub const REFLEX_FIXTURES_DIR_REL: &str = "assets/fixtures/reflex";

/// Expected count of primary hand fixtures (Fixtures 1..=16).
pub const PRIMARY_FIXTURE_COUNT: usize = 16;

/// Expected count of late-subsection hand-case fixtures (§22.20..=§22.25).
pub const LATE_FIXTURE_COUNT: usize = 8;

/// Ordered canonical slugs of the eight late-subsection Reflex hand cases (`N22c-04`).
pub const LATE_SLUGS: [&str; LATE_FIXTURE_COUNT] = [
    "reflex-lift-linear",
    "reflex-lift-abs",
    "reflex-preslip-cart",
    "reflex-lane-cart",
    "reflex-planar-loop",
    "reflex-rimless-autonomous",
    "reflex-two-modes",
    "reflex-sampled-damper",
];

/// Fixture classification inside the Reflex hand-fixture pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixtureKind {
    Primary,
    Late,
}

impl FixtureKind {
    /// Parse `"primary"` or `"late"`.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "primary" => Some(Self::Primary),
            "late" => Some(Self::Late),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Late => "late",
        }
    }
}

/// Exactness classification of a hand fixture's expected output (`N22c-04`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exactness {
    ExactRational,
    ExactDigest,
    ExactVerdict,
    NumericTolerance,
}

impl Exactness {
    /// Parse one of `exact-rational`, `exact-digest`, `exact-verdict`, `numeric-tolerance`.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "exact-rational" => Some(Self::ExactRational),
            "exact-digest" => Some(Self::ExactDigest),
            "exact-verdict" => Some(Self::ExactVerdict),
            "numeric-tolerance" => Some(Self::NumericTolerance),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ExactRational => "exact-rational",
            Self::ExactDigest => "exact-digest",
            Self::ExactVerdict => "exact-verdict",
            Self::NumericTolerance => "numeric-tolerance",
        }
    }
}

/// Milestone and gate activation metadata for a Reflex hand fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activation {
    pub milestone: Milestone,
    pub gates: Vec<String>,
    pub solver_milestone: Option<Milestone>,
    pub verb_milestone: Option<Milestone>,
}

/// Registered negative-control mutant metadata for a Reflex hand fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NegativeControl {
    pub mutant: String,
    pub cx: String,
    pub returns: String,
}

/// Expected-value table for a Reflex hand fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedBlock {
    pub value: String,
    pub unit: String,
    pub tolerance: String,
    pub exactness: Exactness,
    pub fields: BTreeMap<String, String>,
}

/// One parsed and validated `frob.reflex.handfixture/1` record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflexHandFixture {
    pub file: String,
    pub schema: String,
    pub id: String,
    pub kind: FixtureKind,
    pub derived_by: String,
    pub ka: Vec<String>,
    pub slug: String,
    pub tier: Tier,
    pub sites: Vec<Site>,
    pub owner: Vec<String>,
    pub label: String,
    pub origin: String,
    pub activates: Activation,
    pub inputs: BTreeMap<String, String>,
    pub expected: ExpectedBlock,
    pub negative_control: NegativeControl,
}

impl ReflexHandFixture {
    /// Look up a named string field in `[inputs]`.
    #[must_use]
    pub fn input(&self, key: &str) -> Option<&str> {
        self.inputs.get(key).map(String::as_str)
    }

    /// Look up a named string field in `[expected]` (including the required
    /// `value`, `unit`, `tolerance`, and `exactness` fields as well as any
    /// fixture-specific extra keys).
    #[must_use]
    pub fn expected_field(&self, key: &str) -> Option<&str> {
        match key {
            "value" => Some(self.expected.value.as_str()),
            "unit" => Some(self.expected.unit.as_str()),
            "tolerance" => Some(self.expected.tolerance.as_str()),
            "exactness" => Some(self.expected.exactness.as_str()),
            _ => self.expected.fields.get(key).map(String::as_str),
        }
    }

    /// Parse a named `[inputs]` entry as an exact rational number.
    pub fn input_rational(&self, key: &str) -> Result<Rational, ReflexFixtureError> {
        let raw = self
            .input(key)
            .ok_or_else(|| ReflexFixtureError::new(&self.file, format!("missing inputs.{key}")))?;
        parse_exact_rational(raw)
            .map_err(|e| ReflexFixtureError::new(&self.file, format!("inputs.{key}: {e}")))
    }

    /// Parse a named `[expected]` entry as an exact rational number.
    pub fn expected_rational(&self, key: &str) -> Result<Rational, ReflexFixtureError> {
        let raw = self.expected_field(key).ok_or_else(|| {
            ReflexFixtureError::new(&self.file, format!("missing expected.{key}"))
        })?;
        parse_exact_rational(raw)
            .map_err(|e| ReflexFixtureError::new(&self.file, format!("expected.{key}: {e}")))
    }

    /// Parse a named `[expected]` entry as an `f64`.
    pub fn expected_f64(&self, key: &str) -> Result<f64, ReflexFixtureError> {
        let raw = self.expected_field(key).ok_or_else(|| {
            ReflexFixtureError::new(&self.file, format!("missing expected.{key}"))
        })?;
        raw.trim().parse::<f64>().map_err(|e| {
            ReflexFixtureError::new(&self.file, format!("expected.{key} `{raw}`: {e}"))
        })
    }
}

/// Complete loaded Reflex hand-fixture pack (`16` primary + `8` late = `24` fixtures).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflexFixturePack {
    pub fixtures: Vec<ReflexHandFixture>,
}

impl ReflexFixturePack {
    /// Load and validate all fixtures under `<workspace_root>/assets/fixtures/reflex`.
    pub fn load(workspace_root: &Path) -> Result<Self, ReflexFixtureError> {
        load_pack(&workspace_root.join(REFLEX_FIXTURES_DIR_REL))
    }

    /// Look up a fixture by its `id` (or `slug`).
    #[must_use]
    pub fn get(&self, id_or_slug: &str) -> Option<&ReflexHandFixture> {
        self.fixtures
            .iter()
            .find(|f| f.id == id_or_slug || (!f.slug.is_empty() && f.slug == id_or_slug))
    }

    /// Primary fixtures (`kind == FixtureKind::Primary`).
    pub fn primary(&self) -> impl Iterator<Item = &ReflexHandFixture> {
        self.fixtures
            .iter()
            .filter(|f| f.kind == FixtureKind::Primary)
    }

    /// Late-subsection hand cases (`kind == FixtureKind::Late`).
    pub fn late(&self) -> impl Iterator<Item = &ReflexHandFixture> {
        self.fixtures.iter().filter(|f| f.kind == FixtureKind::Late)
    }
}

/// Structured loader / validation error for `frob.reflex.handfixture/1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflexFixtureError {
    pub file: String,
    pub message: String,
}

impl ReflexFixtureError {
    #[must_use]
    pub fn new(file: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            file: file.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for ReflexFixtureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.file, self.message)
    }
}

impl std::error::Error for ReflexFixtureError {}

fn parse_string_list(
    fields: &mut Fields,
    key: &str,
    file: &str,
) -> Result<Vec<String>, ReflexFixtureError> {
    let items = fields
        .require_array(key)
        .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
    let mut out = Vec::with_capacity(items.len());
    for (idx, sp) in items.into_iter().enumerate() {
        let Value::Str(s) = sp.value else {
            return Err(ReflexFixtureError::new(
                file,
                format!("{key}[{idx}]: expected string"),
            ));
        };
        let trimmed = s.trim().to_owned();
        if trimmed.is_empty() {
            return Err(ReflexFixtureError::new(
                file,
                format!("{key}[{idx}]: must not be empty"),
            ));
        }
        out.push(trimmed);
    }
    Ok(out)
}

fn parse_string_map(
    table: Table,
    section: &str,
    file: &str,
) -> Result<BTreeMap<String, String>, ReflexFixtureError> {
    let mut out = BTreeMap::new();
    for (k, sp) in table.into_inner() {
        let Value::Str(s) = sp.value else {
            return Err(ReflexFixtureError::new(
                file,
                format!(
                    "{section}.{k}: expected decimal/rational/text string (no binary float literals)"
                ),
            ));
        };
        let trimmed = s.trim().to_owned();
        if trimmed.is_empty() {
            return Err(ReflexFixtureError::new(
                file,
                format!("{section}.{k}: must not be empty"),
            ));
        }
        out.insert(k, trimmed);
    }
    Ok(out)
}

fn parse_milestone_str(
    raw: &str,
    field: &str,
    file: &str,
) -> Result<Milestone, ReflexFixtureError> {
    Milestone::parse(raw).ok_or_else(|| {
        ReflexFixtureError::new(
            file,
            format!("{field}: invalid milestone `{raw}` (expected M0..M8)"),
        )
    })
}

fn finish_fields<T>(
    mut fields: Fields,
    file: &str,
    parse_body: impl FnOnce(&mut Fields) -> Result<T, ReflexFixtureError>,
) -> Result<T, ReflexFixtureError> {
    match parse_body(&mut fields) {
        Ok(value) => {
            fields
                .finish()
                .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
            Ok(value)
        }
        Err(err) => Err(fields.fail(err)),
    }
}

/// Parse and strictly validate one `frob.reflex.handfixture/1` TOML document.
///
/// Refuses:
/// - Any schema other than `frob.reflex.handfixture/1` (explicitly rejecting `frob.fixture/1`
///   run manifests by schema name).
/// - Any unknown key in top-level, `[activates]`, or `[negative_control]`.
/// - Any non-string value in `[inputs]` or `[expected]` (no binary float literals).
/// - Any `derived_by` value other than `"hand"`.
/// - Missing mutant name, missing activation gate, invalid tier, or invalid execution site.
pub fn parse_handfixture_str(
    input: &str,
    file: &str,
) -> Result<ReflexHandFixture, ReflexFixtureError> {
    let table =
        toml::parse(input.as_bytes()).map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
    finish_fields(Fields::new(table, file), file, |top| {
        let schema = top
            .require_str("schema")
            .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
        if schema != REFLEX_HANDFIXTURE_SCHEMA {
            return Err(ReflexFixtureError::new(
                file,
                format!(
                    "unsupported schema `{schema}` (expected `{REFLEX_HANDFIXTURE_SCHEMA}`; \
                     run manifests `{RUN_FIXTURE_SCHEMA}` are refused by the hand-fixture loader)"
                ),
            ));
        }

        let id = top
            .require_str("id")
            .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
        if id.trim().is_empty() {
            return Err(ReflexFixtureError::new(file, "id must not be empty"));
        }

        let kind_raw = top
            .require_str("kind")
            .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
        let kind = FixtureKind::parse(&kind_raw).ok_or_else(|| {
            ReflexFixtureError::new(
                file,
                format!("kind `{kind_raw}` must be `primary` or `late`"),
            )
        })?;

        let derived_by = top
            .require_str("derived_by")
            .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
        if derived_by.trim() != "hand" {
            return Err(ReflexFixtureError::new(
                file,
                format!(
                    "derived_by `{derived_by}` must be `hand` (never generated from candidate)"
                ),
            ));
        }

        let ka = parse_string_list(top, "ka", file)?;
        let slug = top
            .require_str("slug")
            .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
        if kind == FixtureKind::Late && slug.trim().is_empty() {
            return Err(ReflexFixtureError::new(
                file,
                "late fixture must declare a non-empty `slug`",
            ));
        }

        let tier_raw = top
            .require_str("tier")
            .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
        let tier = Tier::parse(&tier_raw).ok_or_else(|| {
            ReflexFixtureError::new(file, format!("invalid tier `{tier_raw}` (expected G0..G5)"))
        })?;

        let site_strs = parse_string_list(top, "sites", file)?;
        if site_strs.is_empty() {
            return Err(ReflexFixtureError::new(file, "sites must not be empty"));
        }
        let mut sites = Vec::with_capacity(site_strs.len());
        let mut seen_sites = BTreeSet::new();
        for s in &site_strs {
            let site = Site::parse(s).ok_or_else(|| {
                ReflexFixtureError::new(file, format!("invalid execution site `{s}`"))
            })?;
            if !seen_sites.insert(site) {
                return Err(ReflexFixtureError::new(
                    file,
                    format!("duplicate execution site `{s}`"),
                ));
            }
            sites.push(site);
        }

        let owner = parse_string_list(top, "owner", file)?;
        if owner.is_empty() {
            return Err(ReflexFixtureError::new(file, "owner must not be empty"));
        }

        let label = top
            .require_str("label")
            .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
        let origin = top
            .require_str("origin")
            .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
        if !matches!(origin.as_str(), "analytic" | "synthetic") {
            return Err(ReflexFixtureError::new(
                file,
                format!("origin `{origin}` must be `analytic` or `synthetic`"),
            ));
        }

        // [activates]
        let act_tbl = top
            .require_table("activates")
            .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
        let activates = finish_fields(
            Fields::new(act_tbl, format!("{file}:activates")),
            file,
            |act| {
                let ms_raw = act
                    .require_str("milestone")
                    .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
                let milestone = parse_milestone_str(&ms_raw, "activates.milestone", file)?;
                let gates = parse_string_list(act, "gates", file)?;
                if gates.is_empty() {
                    return Err(ReflexFixtureError::new(
                        file,
                        "activates.gates must name at least one gate",
                    ));
                }
                let solver_milestone = match act
                    .opt_str("solver_milestone")
                    .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?
                {
                    Some(raw) => Some(parse_milestone_str(
                        &raw,
                        "activates.solver_milestone",
                        file,
                    )?),
                    None => None,
                };
                let verb_milestone = match act
                    .opt_str("verb_milestone")
                    .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?
                {
                    Some(raw) => Some(parse_milestone_str(&raw, "activates.verb_milestone", file)?),
                    None => None,
                };
                Ok(Activation {
                    milestone,
                    gates,
                    solver_milestone,
                    verb_milestone,
                })
            },
        )?;

        // [inputs]
        let inputs_tbl = top
            .require_table("inputs")
            .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
        let inputs = parse_string_map(inputs_tbl, "inputs", file)?;
        if inputs.is_empty() {
            return Err(ReflexFixtureError::new(
                file,
                "inputs table must not be empty",
            ));
        }

        // [expected]
        let expected_tbl = top
            .require_table("expected")
            .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
        let mut expected_map = parse_string_map(expected_tbl, "expected", file)?;
        let exp_value = expected_map
            .remove("value")
            .ok_or_else(|| ReflexFixtureError::new(file, "missing expected.value"))?;
        let exp_unit = expected_map
            .remove("unit")
            .ok_or_else(|| ReflexFixtureError::new(file, "missing expected.unit"))?;
        let exp_tol = expected_map
            .remove("tolerance")
            .ok_or_else(|| ReflexFixtureError::new(file, "missing expected.tolerance"))?;
        let exp_exact_raw = expected_map
            .remove("exactness")
            .ok_or_else(|| ReflexFixtureError::new(file, "missing expected.exactness"))?;
        let exactness = Exactness::parse(&exp_exact_raw).ok_or_else(|| {
            ReflexFixtureError::new(
                file,
                format!(
                    "expected.exactness `{exp_exact_raw}` must be exact-rational, exact-digest, \
                     exact-verdict, or numeric-tolerance"
                ),
            )
        })?;

        // [negative_control]
        let nc_tbl = top
            .require_table("negative_control")
            .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
        let negative_control = finish_fields(
            Fields::new(nc_tbl, format!("{file}:negative_control")),
            file,
            |nc| {
                let mutant = nc
                    .require_str("mutant")
                    .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
                if mutant.trim().is_empty() {
                    return Err(ReflexFixtureError::new(
                        file,
                        "negative_control.mutant must not be empty",
                    ));
                }
                let cx = nc
                    .require_str("cx")
                    .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
                let returns = nc
                    .require_str("returns")
                    .map_err(|e| ReflexFixtureError::new(file, e.to_string()))?;
                if returns.trim().is_empty() {
                    return Err(ReflexFixtureError::new(
                        file,
                        "negative_control.returns must not be empty",
                    ));
                }
                Ok(NegativeControl {
                    mutant,
                    cx,
                    returns,
                })
            },
        )?;

        Ok(ReflexHandFixture {
            file: file.to_owned(),
            schema,
            id,
            kind,
            derived_by,
            ka,
            slug,
            tier,
            sites,
            owner,
            label,
            origin,
            activates,
            inputs,
            expected: ExpectedBlock {
                value: exp_value,
                unit: exp_unit,
                tolerance: exp_tol,
                exactness,
                fields: expected_map,
            },
            negative_control,
        })
    })
}

/// Load and structurally validate every `.toml` file under `dir`.
pub fn load_pack(dir: &Path) -> Result<ReflexFixturePack, ReflexFixtureError> {
    let dir_str = dir.display().to_string();
    let entries = fs::read_dir(dir)
        .map_err(|e| ReflexFixtureError::new(&dir_str, format!("read_dir failed: {e}")))?;

    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry
            .map_err(|e| ReflexFixtureError::new(&dir_str, format!("dir entry error: {e}")))?;
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) == Some("toml") {
            paths.push(p);
        }
    }
    paths.sort();

    let mut fixtures = Vec::with_capacity(paths.len());
    let mut seen_ids = BTreeSet::new();
    let mut seen_slugs = BTreeSet::new();
    let mut primary_count = 0usize;
    let mut late_count = 0usize;

    for p in paths {
        let fname = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("<non-utf8>")
            .to_owned();
        let text = fs::read_to_string(&p)
            .map_err(|e| ReflexFixtureError::new(&fname, format!("read failed: {e}")))?;
        let fx = parse_handfixture_str(&text, &fname)?;
        if !seen_ids.insert(fx.id.clone()) {
            return Err(ReflexFixtureError::new(
                &fname,
                format!("duplicate fixture id `{}`", fx.id),
            ));
        }
        if !fx.slug.is_empty() && !seen_slugs.insert(fx.slug.clone()) {
            return Err(ReflexFixtureError::new(
                &fname,
                format!("duplicate fixture slug `{}`", fx.slug),
            ));
        }
        match fx.kind {
            FixtureKind::Primary => primary_count += 1,
            FixtureKind::Late => late_count += 1,
        }
        fixtures.push(fx);
    }

    if primary_count != PRIMARY_FIXTURE_COUNT || late_count != LATE_FIXTURE_COUNT {
        return Err(ReflexFixtureError::new(
            &dir_str,
            format!(
                "expected {PRIMARY_FIXTURE_COUNT} primary + {LATE_FIXTURE_COUNT} late fixtures, \
                 found {primary_count} primary + {late_count} late"
            ),
        ));
    }

    // Verify tier placement rule (AC6): fixture 5 (`reflex-05-zero-residual`) under G5,
    // all other fixtures under G1.
    for fx in &fixtures {
        let want_tier = if fx.id == "reflex-05-zero-residual" {
            Tier::G5Determinism
        } else {
            Tier::G1KnownAnswers
        };
        if fx.tier != want_tier {
            return Err(ReflexFixtureError::new(
                &fx.file,
                format!(
                    "fixture `{}` declared tier {:?}, expected {:?}",
                    fx.id, fx.tier, want_tier
                ),
            ));
        }
    }

    // Verify all 8 late slugs appear in exact canonical table order.
    let actual_late: Vec<&str> = fixtures
        .iter()
        .filter(|f| f.kind == FixtureKind::Late)
        .map(|f| f.slug.as_str())
        .collect();
    if actual_late != LATE_SLUGS {
        return Err(ReflexFixtureError::new(
            &dir_str,
            format!("late fixture slugs {actual_late:?} do not match canonical {LATE_SLUGS:?}"),
        ));
    }

    Ok(ReflexFixturePack { fixtures })
}

/// Cross-validate every fixture's activation gates and negative-control mutant against
/// `registries/gates.toml` and `crates/frob-conformance/registry/counterexamples.toml`.
pub fn validate_pack_against_registries(
    pack: &ReflexFixturePack,
    gates: &GateRegistry,
    counterexamples: &Counterexamples,
) -> Result<(), ReflexFixtureError> {
    let cx_by_id: BTreeMap<&str, _> = counterexamples
        .all()
        .iter()
        .filter(|c| !c.id.is_empty())
        .map(|c| (c.id.as_str(), c))
        .collect();

    for fx in &pack.fixtures {
        if fx.activates.gates.is_empty() {
            return Err(ReflexFixtureError::new(
                &fx.file,
                format!("fixture `{}` missing activation gate", fx.id),
            ));
        }
        for g in &fx.activates.gates {
            if !gates.is_control_target(g) {
                return Err(ReflexFixtureError::new(
                    &fx.file,
                    format!(
                        "fixture `{}` names unregistered activation gate `{g}`",
                        fx.id
                    ),
                ));
            }
        }
        if fx.negative_control.mutant.trim().is_empty() {
            return Err(ReflexFixtureError::new(
                &fx.file,
                format!("fixture `{}` missing negative_control.mutant", fx.id),
            ));
        }
        if !fx.negative_control.cx.is_empty() {
            let cx = cx_by_id
                .get(fx.negative_control.cx.as_str())
                .ok_or_else(|| {
                    ReflexFixtureError::new(
                        &fx.file,
                        format!(
                            "fixture `{}` cites unregistered counterexample `{}`",
                            fx.id, fx.negative_control.cx
                        ),
                    )
                })?;
            let has_plant = cx.plant.iter().any(|p| p.id == fx.negative_control.mutant);
            if !has_plant {
                return Err(ReflexFixtureError::new(
                    &fx.file,
                    format!(
                        "fixture `{}` mutant `{}` not registered as a plant on `{}`",
                        fx.id, fx.negative_control.mutant, fx.negative_control.cx
                    ),
                ));
            }
        }
    }
    Ok(())
}

// ============================================================================
// Independent exact-rational and host-arithmetic evaluators (share nothing with
// mechanism crates; deterministic across platforms).
// ============================================================================

/// Parse an exact integer (`"50"`), fraction (`"25/3"`, `"-1/2"`), or terminating decimal
/// (`"0.400"`, `"39.24"`, `"0.00005"`) into a reduced [`Rational`] without floating-point rounding.
pub fn parse_exact_rational(raw: &str) -> Result<Rational, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("empty rational literal".to_owned());
    }
    if let Some((num_s, den_s)) = s.split_once('/') {
        return Rational::parse_pair_strict(num_s.trim(), den_s.trim())
            .map_err(|e| format!("invalid fraction `{s}`: {e}"));
    }
    if let Some((whole_s, frac_s)) = s.split_once('.') {
        if frac_s.is_empty() || !frac_s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("invalid decimal `{s}`"));
        }
        let (neg, whole_digits) = match whole_s.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, whole_s.strip_prefix('+').unwrap_or(whole_s)),
        };
        if whole_digits.is_empty() || !whole_digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("invalid decimal `{s}`"));
        }
        let combined = format!("{whole_digits}{frac_s}");
        let trimmed = combined.trim_start_matches('0');
        let num_str = if trimmed.is_empty() {
            "0".to_owned()
        } else if neg {
            format!("-{trimmed}")
        } else {
            trimmed.to_owned()
        };
        let mut den_str = String::with_capacity(1 + frac_s.len());
        den_str.push('1');
        for _ in 0..frac_s.len() {
            den_str.push('0');
        }
        let num = BigInt::parse_strict(&num_str)
            .map_err(|e| format!("invalid decimal `{s}` numerator: {e}"))?;
        let den = BigInt::parse_strict(&den_str)
            .map_err(|e| format!("invalid decimal `{s}` denominator: {e}"))?;
        return Rational::new(num, den).map_err(|e| format!("invalid decimal `{s}`: {e}"));
    }
    let clean = s.strip_prefix('+').unwrap_or(s);
    Rational::parse_pair_strict(clean, "1").map_err(|e| format!("invalid integer `{s}`: {e}"))
}

/// Rimless wheel fixed-point return-map formula (`N22c-04` Fixture 7, KA-560, GB-27).
///
/// For `spokes` evenly spaced spokes (half-angle `alpha = pi / spokes`), leg length `leg_length_m`,
/// downhill slope `slope_rad`, and gravity `g`:
/// - `c = cos(2 * alpha)`, return-map multiplier `c^2`
/// - `b = (4 * g / l) * sin(alpha) * sin(slope_rad)`
/// - Fixed point `omega*^2 = c^2 * b / (1 - c^2)`, returning `None` when `b <= 0` (uphill/flat)
///   or `1 - c^2 <= 0`.
#[must_use]
pub fn rimless_wheel_fixed_point(
    spokes: u32,
    leg_length_m: f64,
    slope_rad: f64,
    g: f64,
) -> Option<(f64, f64, f64)> {
    if spokes < 3 || leg_length_m <= 0.0 || g <= 0.0 {
        return None;
    }
    let alpha = std::f64::consts::PI / f64::from(spokes);
    let c = (2.0 * alpha).cos();
    let c2 = c * c;
    let denom = 1.0 - c2;
    if denom <= 0.0 {
        return None;
    }
    let b = (4.0 * g / leg_length_m) * alpha.sin() * slope_rad.sin();
    if b <= 0.0 {
        return None;
    }
    let omega_sq = (c2 * b) / denom;
    Some((c2, omega_sq, omega_sq.sqrt()))
}

/// Exact sequential-impact first-end departure speed ratio `2*beta*(1 - beta)/(1 + beta)^2`
/// for a uniform rigid bar hitting two supports (`N22c-04` Fixture 9, KA-563).
pub fn bar_first_end_departure_ratio(beta: &Rational) -> Result<Rational, String> {
    let one = Rational::one();
    let two = Rational::from_i64(2);
    let one_minus_beta = one.sub(beta).map_err(|e| e.to_string())?;
    let one_plus_beta = one.add(beta).map_err(|e| e.to_string())?;
    let denom = one_plus_beta.pow_u32(2).map_err(|e| e.to_string())?;
    let num = two
        .mul(beta)
        .map_err(|e| e.to_string())?
        .mul(&one_minus_beta)
        .map_err(|e| e.to_string())?;
    num.div(&denom).map_err(|e| e.to_string())
}

/// Exact discrete-tick pre-slip stopping distance `v^2 / two_a_slip + dt * v`
/// (`N22c-04` Late row 3, `reflex-preslip-cart`).
pub fn preslip_stop_distance(
    v: &Rational,
    two_a_slip: &Rational,
    dt: &Rational,
) -> Result<Rational, String> {
    let v_sq = v.pow_u32(2).map_err(|e| e.to_string())?;
    let brake = v_sq.div(two_a_slip).map_err(|e| e.to_string())?;
    let coast = dt.mul(v).map_err(|e| e.to_string())?;
    brake.add(&coast).map_err(|e| e.to_string())
}
