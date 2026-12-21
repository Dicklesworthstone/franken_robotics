//! G3 relation contracts, addressable scenarios and persistent counterexamples (N38a-14).
//! The owning subsystem supplies the two executions, comparison and lossless scenario codec.

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::Path;

use frob_core::registry::toml::{self, Value};
use frob_core::testkit::prop::{Gen, Shrink, base_seed, shrink};
use frob_core::testkit::registry::{CompareKind, ControlKind, Controls, RelationRow, Relations};

use crate::tiers::{Ctx, Measured, Milestone, Outcome, Site, TierTable};

pub const GATE: &str = "GATE-GAUNT-03";
pub const TARGET: u64 = 10_000;
pub const REFEREE_COUNT: u64 = 1_000;
pub const MUTATION_LIMIT: u64 = 1_000;
const REGRESSIONS: &str = "crates/frob-conformance/registry/relation_regressions";

/// Both the qualification coin worlds and the fair-sign study are synthetic
/// null campaigns by construction (N38a-16). This applies to mutants too.
pub(crate) fn synthetic_campaign(id: &str) -> bool {
    matches!(id, "MR-13" | "MR-14")
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn valid_id(id: &str) -> bool {
    id.strip_prefix("MR-")
        .is_some_and(|suffix| digits(suffix.strip_prefix('C').unwrap_or(suffix)))
}

/// The testkit reader owns append-only numbering and TOML syntax. Check semantics
/// here, in both directions, including reused catalogue plants.
pub fn validate(relations: &Relations, controls: &Controls) -> Result<(), String> {
    let mut referenced = BTreeSet::new();
    for row in relations.all() {
        let id = &row.id;
        if !valid_id(id)
            || row.statement.trim().is_empty()
            || row.source.is_empty()
            || row.source.iter().any(|s| s.trim().is_empty())
            || row.entry != format!("mr:{id}")
            || row.owner.trim().is_empty()
            || Milestone::parse(&row.due).is_none()
        {
            return Err(format!(
                "{id}: invalid identity, statement, source, entry, owner or due milestone"
            ));
        }
        let mut sites = BTreeSet::new();
        if row.sites.is_empty()
            || row
                .sites
                .iter()
                .any(|s| !sites.insert(s) || Site::parse(s).is_none_or(|site| site.as_str() != s))
        {
            return Err(format!("{id}: missing, invalid or repeated site"));
        }
        if matches!(row.compare, CompareKind::Bound | CompareKind::Order)
            && row.bound.trim().is_empty()
        {
            return Err(format!("{id}: comparison requires a bound"));
        }
        if let Some(origin) = &row.generated_from
            && !origin
                .split_once(".S")
                .is_some_and(|(construction, statement)| {
                    construction
                        .strip_prefix("C-")
                        .is_some_and(|n| n.len() == 2 && digits(n))
                        && digits(statement)
                        && row.source.iter().any(|s| s == construction)
                })
        {
            return Err(format!(
                "{id}: invalid generated_from {origin} for these sources"
            ));
        }
        let mut plants = BTreeSet::new();
        let mut features = BTreeSet::new();
        let mut names = BTreeSet::new();
        if row.mutations.is_empty() {
            return Err(format!("reason=relation-without-control {id}: no mutation"));
        }
        for m in &row.mutations {
            let invalid = || {
                format!(
                    "reason=relation-without-control {id} {} ({})",
                    m.control, m.feature
                )
            };
            let c = controls.get(&m.control).ok_or_else(invalid)?;
            if c.kind != ControlKind::Mutation
                || c.feature.as_deref() != Some(m.feature.as_str())
                || m.name.trim().is_empty()
                || m.text.trim().is_empty()
                || !names.insert(&m.name)
                || !plants.insert(&m.control)
                || !features.insert(&m.feature)
                || m.feature.trim().is_empty()
                || m.feature.starts_with("mut-")
                || (c.seed.starts_with("MR-")
                    && (c.seed != *id || m.feature != c.id.to_ascii_lowercase()))
                || !c.gate.iter().any(|g| g == GATE)
                || row
                    .source
                    .iter()
                    .filter(|s| s.starts_with("GATE-"))
                    .any(|g| !c.gate.contains(g))
            {
                return Err(invalid());
            }
            referenced.insert(&c.id);
        }
    }
    for control in controls.all() {
        if control.kind == ControlKind::Mutation
            && (control.seed.starts_with("MR-") || control.gate.iter().any(|g| g == GATE))
            && !referenced.contains(&control.id)
        {
            return Err(format!(
                "reason=control-without-relation {} {}",
                control.id, control.seed
            ));
        }
    }
    Ok(())
}

/// Reject a detached callback, including one that ran without its requested plant.
pub(crate) fn check_outcome(
    row: &RelationRow,
    ctx: &Ctx,
    mutant: bool,
    outcome: Outcome,
) -> Outcome {
    let campaign = synthetic_campaign(&row.id);
    let marked = match &outcome {
        Outcome::Pass { synthetic, .. } | Outcome::Fail { synthetic, .. } => Some(*synthetic),
        _ => None,
    };
    let reject = |first_diff| Outcome::Fail {
        first_diff,
        measured: None,
        determinism: None,
        synthetic: campaign || marked == Some(true),
    };
    if campaign && marked == Some(false) {
        return reject(format!(
            "reason=origin-label-mismatch {}@{}",
            row.id,
            ctx.site.as_str()
        ));
    }
    if mutant {
        if let Outcome::Fail { first_diff, .. } = &outcome
            && row.mutations.iter().any(|m| {
                first_diff.starts_with(&format!(
                    "{} reports at least one violation feature={} ",
                    row.id, m.feature
                )) || first_diff.starts_with(&format!(
                    "reason=mutation-survived {} feature={} ",
                    row.id, m.feature
                ))
            })
        {
            return outcome;
        }
        return reject(format!(
            "reason=mutation-stale {}@{}",
            row.id,
            ctx.site.as_str()
        ));
    }
    if let Outcome::Pass { measured, .. } = &outcome
        && !measured.as_ref().is_some_and(|m| {
            m.name == "relation_scenarios"
                && m.value
                    .parse::<u64>()
                    .is_ok_and(|n| n > 0 && Some(n) == ctx.effective_count())
        })
    {
        return reject(format!("{}: missing or incorrect scenario count", row.id));
    }
    outcome
}

/// Check all registered site bindings in both directions. Before a relation
/// comes due its owner may still supply a missing entry.
pub fn check_bindings(
    rows: &Relations,
    table: &TierTable,
    milestone: Milestone,
) -> Result<(), String> {
    let mut missing = Vec::new();
    for row in rows.all() {
        for site in &row.sites {
            let key = format!("{}@{site}", row.entry);
            let Some(entry) = table.get(&key) else {
                if Milestone::parse(&row.due).is_some_and(|due| due <= milestone) {
                    missing.push(key);
                }
                continue;
            };
            if entry.site.as_str() != site
                || !entry.gates.contains(&GATE)
                || entry.milestone.as_str() != row.due
                || entry.target_count != Some(TARGET)
                || row
                    .mutations
                    .iter()
                    .any(|m| !entry.controls.contains(&m.control.as_str()))
            {
                return Err(format!("invalid G3 binding {key}"));
            }
        }
    }
    if !missing.is_empty() {
        return Err(format!("reason=due-unbound {}", missing.join(", ")));
    }
    for entry in table
        .entries()
        .iter()
        .filter(|e| e.id.starts_with("mr:MR-"))
    {
        let stem = entry.id.split('@').next().unwrap_or_default();
        if !rows
            .all()
            .iter()
            .any(|r| r.entry == stem && r.sites.iter().any(|s| s == entry.site.as_str()))
        {
            return Err(format!("unregistered G3 entry {}", entry.id));
        }
    }
    Ok(())
}

/// Implementations must compare observations in the same frame. The test kit
/// shrinks scenarios, so a regression stores the input itself, not a seed that
/// would regenerate its larger parent.
pub trait Relation {
    type Scenario: Shrink + PartialEq;
    type Observed;
    fn scenario(&self, g: &mut Gen) -> Self::Scenario;
    fn base(&self, scenario: &Self::Scenario, site: Site) -> Self::Observed;
    fn follow_up(&self, scenario: &Self::Scenario, site: Site) -> Self::Observed;
    fn compare(&self, a: &Self::Observed, b: &Self::Observed) -> Result<(), String>;
    fn encode(&self, scenario: &Self::Scenario) -> Vec<u8>;
    fn decode(&self, bytes: &[u8]) -> Result<Self::Scenario, String>;
    /// Identify the actual branch compiled into the owning crate.
    fn planted_feature(&self) -> Option<&'static str> {
        None
    }
}

#[must_use]
pub fn generator(id: &str, seed: u64, index: u64) -> Gen {
    Gen::new(base_seed("frob-conformance", id, seed), index)
}

fn regressions<R: Relation>(path: &Path, site: Site, r: &R) -> Result<Vec<R::Scenario>, String> {
    let bytes = match fs::read(path) {
        Ok(data) => data,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let doc = toml::parse(&bytes).map_err(|e| e.to_string())?;
    let rows = doc
        .get("regression")
        .and_then(Value::as_array)
        .ok_or("missing regression rows")?;
    let mut scenarios = Vec::new();
    for item in rows {
        let row = item.value.as_table().ok_or("invalid regression row")?;
        let source = row
            .get("site")
            .and_then(Value::as_str)
            .and_then(Site::parse)
            .ok_or("invalid regression site")?;
        let hex = row
            .get("scenario_hex")
            .and_then(Value::as_str)
            .ok_or("missing scenario_hex")?;
        if !hex.is_ascii() || !hex.len().is_multiple_of(2) {
            return Err("bad scenario encoding".into());
        }
        let raw = hex
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                let digits = std::str::from_utf8(pair).map_err(|e| e.to_string())?;
                u8::from_str_radix(digits, 16).map_err(|e| e.to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        if source == site {
            scenarios.push(r.decode(&raw)?);
        }
    }
    Ok(scenarios)
}

fn store<R: Relation>(
    path: &Path,
    ctx: &Ctx,
    r: &R,
    case: u64,
    minimal: &R::Scenario,
) -> Result<(), String> {
    use std::fmt::Write as _;
    let bytes = r.encode(minimal);
    if &r.decode(&bytes)? != minimal {
        return Err("scenario codec failed to round-trip".into());
    }
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(hex, "{byte:02x}").map_err(|e| e.to_string())?;
    }
    let record = format!(
        "\n[[regression]]\nsite = \"{}\"\nseed = \"{}\"\ncase = \"{case}\"\nscenario_hex = \"{hex}\"\n",
        ctx.site.as_str(),
        ctx.seed
    );
    fs::create_dir_all(path.parent().ok_or("missing regression directory")?)
        .map_err(|e| e.to_string())?;
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(record.as_bytes()))
        .map_err(|e| e.to_string())
}

/// Execute one registered site. Replays precede fresh draws and do not
/// discharge any of the release sample budget.
pub fn run<R: Relation>(ctx: &Ctx, id: &str, r: &R) -> Outcome {
    if !valid_id(id) {
        return Outcome::fail(format!("invalid relation id {id}"));
    }
    let mut result = run_scenarios(ctx, id, r);
    if let Outcome::Pass { synthetic, .. } | Outcome::Fail { synthetic, .. } = &mut result {
        *synthetic |= synthetic_campaign(id);
    }
    result
}

fn run_scenarios<R: Relation>(ctx: &Ctx, id: &str, r: &R) -> Outcome {
    let path = ctx
        .workspace_root
        .join(REGRESSIONS)
        .join(format!("{id}.toml"));
    let planted = r.planted_feature();
    let mut count = ctx
        .requested_count
        .unwrap_or(if ctx.site == Site::Referee {
            REFEREE_COUNT
        } else {
            TARGET
        })
        .min(TARGET);
    if planted.is_some() {
        count = count.min(MUTATION_LIMIT);
    }
    if count == 0 {
        return Outcome::fail("empty scenario budget");
    }
    let compare = |s: &R::Scenario| r.compare(&r.base(s, ctx.site), &r.follow_up(s, ctx.site));
    let saved = match regressions(&path, ctx.site, r) {
        Ok(s) => s,
        Err(e) => return Outcome::fail(format!("{id} {}: {e}", path.display())),
    };
    let measurement = |n: u64| {
        Measured::exact(
            "relation_scenarios",
            n.to_string(),
            "scenarios",
            "violations == 0",
        )
    };
    let failure = |n, detail: String| {
        let mut measured = measurement(n);
        measured.met = false;
        Outcome::Fail {
            first_diff: detail,
            measured: Some(measured),
            determinism: None,
            synthetic: false,
        }
    };
    let violation = |n, location: String, detail: String| {
        let plant = planted.map_or(String::new(), |f| format!(" feature={f}"));
        failure(
            n,
            format!("{id} reports at least one violation{plant} {location}: {detail}"),
        )
    };
    for (index, s) in saved.iter().enumerate() {
        if let Err(detail) = compare(s) {
            return violation(0, format!("regression={index}"), detail);
        }
    }
    for case in 0..count {
        let scenario = r.scenario(&mut generator(id, ctx.seed, case));
        if let Err(detail) = compare(&scenario) {
            let (minimal, steps) = shrink(scenario, |s| compare(s).is_ok());
            // A deliberately broken binary must never contaminate the baseline corpus.
            if planted.is_none()
                && let Err(e) = store(&path, ctx, r, case, &minimal)
            {
                return Outcome::fail(format!(
                    "{id} case={case} {detail}, cannot store regression: {e}"
                ));
            }
            return violation(
                case + 1,
                format!("case={case} shrink_steps={steps}"),
                detail,
            );
        }
    }
    if let Some(f) = planted {
        return failure(
            count,
            format!("reason=mutation-survived {id} feature={f} scenarios={count}"),
        );
    }
    Outcome::pass(measurement(count))
}
