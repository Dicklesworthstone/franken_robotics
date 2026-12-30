//! The eight facts that tie the nine artifacts of Appendix L together (`NJL-07`).
//!
//! Each fact reads values from the canonical form of the resolved files, or from the expected values
//! that an artifact's Bead keeps beside them. The files and the places inside them are the constants
//! below; the Bead that enters an artifact adjusts them if its format puts a value elsewhere.

use std::collections::BTreeSet;
use std::path::Path;

use frob_core::exact::{Budget, Rational};

use super::fields::{document, quantity, shown};
use super::{IdentityMap, Tree};
use crate::e2e::json::JsonValue;
use crate::exit::open::Milestone;

const DESIGN: &str = "L1/quad-tray.resolved.fbot.json";
const DESIGN_DERIVED: &str = "L1/derived.expect.json";
const MODULE: &str = "L2/leg-3r-qdd.resolved.fmodule.json";
const TASK: &str = "L3/kitchen-tray.canonical.ftask.json";
const ANSWER: &str = "L4/answer.refined.expect.json";
const ENERGY: &str = "L5/pass_counter_stop.resolved.fenergy.json";
const WORLD: &str = "L6/kitchen-tray.resolved.fmcw.json";
const WORLD_INVARIANTS: &str = "L6/invariants.expect.json";
const LISTING: &str = "L7/listing.resolved.json";
const ENTRY_E2: &str = "L7/e2.resolved.frobcert.json";
const PLAN: &str = "L8/plan.resolved.json";
const SESSION: &str = "L9/session.expect.json";

const TASK_ID: &str = "t:kitchen-tray@88c1…";
const DESIGN_ID: &str = "d:7a3e…";
const EDITED_DESIGN_ID: &str = "d:c05b…";

/// The cell in whose centre the design of L.1 sits.
const CELL: &str = "c:06a";

/// The draw of L.3 that covers an edit of L.6, by the last part of the edit's path.
const EDIT_DRAWS: [(&str, &str); 3] = [
    ("film", "film"),
    ("closer_torque", "closer-torque"),
    ("fill", "tray-fill"),
];

/// One comparison of a fact, both sides in the same normal form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub observed: String,
    pub expected: String,
}

impl Check {
    fn new(name: &str, observed: impl ToString, expected: impl ToString) -> Self {
        Self {
            name: name.to_owned(),
            observed: observed.to_string(),
            expected: expected.to_string(),
        }
    }

    #[must_use]
    pub fn holds(&self) -> bool {
        self.observed == self.expected
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    Fail,
    /// Artifacts that the fact reads and the manifest does not hold.
    NotDue(Vec<&'static str>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactResult {
    pub number: u8,
    pub title: &'static str,
    pub reads: &'static [&'static str],
    /// The first milestone at which every artifact that the fact reads is due.
    pub since: Milestone,
    pub outcome: Outcome,
    pub checks: Vec<Check>,
}

struct Fact {
    number: u8,
    title: &'static str,
    reads: &'static [&'static str],
    since: Milestone,
    evaluate: fn(&Docs<'_>) -> Result<Vec<Check>, String>,
}

const FACTS: [Fact; 8] = [
    Fact {
        number: 1,
        title: "The design sits at the centre of the inner cell c:06a",
        reads: &["L1", "L4"],
        since: Milestone::M1,
        evaluate: cell_centre,
    },
    Fact {
        number: 2,
        title: "The module's body is the limb of the design, and four modules use up its heat sink",
        reads: &["L1", "L2"],
        since: Milestone::M1,
        evaluate: module_equals_limb,
    },
    Fact {
        number: 3,
        title: "World, plan and session name the task, and the plan is its default study",
        reads: &["L3", "L6", "L8", "L9"],
        since: Milestone::M3,
        evaluate: study_defaults,
    },
    Fact {
        number: 4,
        title: "The margin of the binding atom follows from the tilt",
        reads: &["L3", "L6"],
        since: Milestone::M3,
        evaluate: margin,
    },
    Fact {
        number: 5,
        title: "The three edits of the world are the three interventions, each on a drawn quantity",
        reads: &["L3", "L6", "L9"],
        since: Milestone::M3,
        evaluate: three_edits,
    },
    Fact {
        number: 6,
        title: "The bundle covers the thirteen cells of the refined answer with its forces and root",
        reads: &["L4", "L7", "L9"],
        since: Milestone::M3,
        evaluate: partition_thirteen,
    },
    Fact {
        number: 7,
        title: "The plan compares the design with its edit, and the receipt is entry e6",
        reads: &["L1", "L7", "L8", "L9"],
        since: Milestone::M3,
        evaluate: receipt_index,
    },
    Fact {
        number: 8,
        title: "Every body on the load path is a body of the compiled design",
        reads: &["L1", "L5"],
        since: Milestone::M4,
        evaluate: load_path,
    },
];

/// Evaluate every fact whose artifacts are in the manifest.
#[must_use]
pub fn evaluate(tree: &Tree, dir: &Path) -> Vec<FactResult> {
    let present = tree.manifest.artifacts();
    FACTS
        .iter()
        .map(|fact| {
            let missing: Vec<&str> = fact
                .reads
                .iter()
                .copied()
                .filter(|a| !present.contains(a))
                .collect();
            let (outcome, checks) = if missing.is_empty() {
                let checks = (fact.evaluate)(&Docs { tree, dir })
                    .unwrap_or_else(|e| vec![Check::new("readable", e, "readable")]);
                let holds = !checks.is_empty() && checks.iter().all(Check::holds);
                (if holds { Outcome::Pass } else { Outcome::Fail }, checks)
            } else {
                (Outcome::NotDue(missing), Vec::new())
            };
            FactResult {
                number: fact.number,
                title: fact.title,
                reads: fact.reads,
                since: fact.since,
                outcome,
                checks,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

struct Docs<'a> {
    tree: &'a Tree,
    dir: &'a Path,
}

struct Doc {
    path: &'static str,
    value: JsonValue,
}

impl Docs<'_> {
    fn read(&self, path: &'static str) -> Result<Doc, String> {
        let value = document(self.tree, self.dir, path).map_err(|e| e.to_string())?;
        Ok(Doc { path, value })
    }

    fn identity(&self, abbrev: &str) -> Result<String, String> {
        full(&self.tree.identities, abbrev)
    }
}

fn full(map: &IdentityMap, abbrev: &str) -> Result<String, String> {
    match map.get(abbrev) {
        Some(row) if !row.full.is_empty() => Ok(row.full.clone()),
        Some(_) => Err(format!("`{abbrev}` is not blessed")),
        None => Err(format!("`{abbrev}` is not in the identity map")),
    }
}

impl Doc {
    fn at(&self, pointer: &str) -> Result<&JsonValue, String> {
        self.value
            .pointer(pointer)
            .ok_or_else(|| format!("{}: nothing at {pointer}", self.path))
    }

    fn text(&self, pointer: &str) -> Result<String, String> {
        text(self.at(pointer)?).ok_or_else(|| format!("{}: {pointer} is no text", self.path))
    }

    fn list(&self, pointer: &str) -> Result<&[JsonValue], String> {
        let found = self.at(pointer)?;
        found
            .as_array()
            .ok_or_else(|| format!("{}: {pointer} is no list", self.path))
    }

    /// The member of a list whose `key` has the given value.
    fn row(&self, pointer: &str, key: &str, value: &str) -> Result<&JsonValue, String> {
        self.list(pointer)?
            .iter()
            .find(|row| row.get(key).and_then(JsonValue::as_str) == Some(value))
            .ok_or_else(|| format!("{}: no {key} `{value}` in {pointer}", self.path))
    }

    /// A number with its unit, `1/7 m`, and the unit apart.
    fn number(&self, pointer: &str) -> Result<(Rational, String), String> {
        let text = self.text(pointer)?;
        let (value, unit) =
            quantity(&text).ok_or_else(|| format!("{}: {pointer} is `{text}`", self.path))?;
        Ok((value, unit.to_owned()))
    }
}

fn text(value: &JsonValue) -> Option<String> {
    match value {
        JsonValue::String(s) | JsonValue::Number(s) => Some(s.clone()),
        _ => None,
    }
}

fn member<'a>(row: &'a JsonValue, name: &str) -> Result<&'a JsonValue, String> {
    row.get(name)
        .ok_or_else(|| format!("no `{name}` in {}", shown(Some(row))))
}

fn member_text(row: &JsonValue, name: &str) -> Result<String, String> {
    text(member(row, name)?).ok_or_else(|| format!("`{name}` is no text"))
}

/// Numbers in lowest terms, everything else as it is.
fn normal(value: &JsonValue) -> Result<String, String> {
    let text = text(value).ok_or_else(|| format!("{} is no scalar", shown(Some(value))))?;
    Ok(match quantity(&text) {
        Some((number, "")) => number.to_string(),
        Some((number, unit)) => format!("{number} {unit}"),
        None => text,
    })
}

fn labels(values: &[JsonValue]) -> Result<BTreeSet<String>, String> {
    values
        .iter()
        .map(|v| {
            let label = v.as_str().ok_or("a label is no text")?;
            Ok(label.to_owned())
        })
        .collect()
}

fn joined<T: AsRef<str>>(items: impl IntoIterator<Item = T>) -> String {
    let items: Vec<String> = items.into_iter().map(|s| s.as_ref().to_owned()).collect();
    items.join(" ")
}

fn budget() -> Budget {
    Budget::new("golden story", "printed values", 4096)
}

fn exact<T>(result: Result<T, frob_core::exact::Error>) -> Result<T, String> {
    result.map_err(|e| e.to_string())
}

fn whole(n: u32) -> Result<Rational, String> {
    exact(Rational::parse_design(&n.to_string(), &mut budget()))
}

// ---------------------------------------------------------------------------
// The facts
// ---------------------------------------------------------------------------

fn cell_centre(docs: &Docs<'_>) -> Result<Vec<Check>, String> {
    let (design, answer) = (docs.read(DESIGN)?, docs.read(ANSWER)?);
    let cell = answer.row("/cells", "label", CELL)?;
    let side = |name: &str| -> Result<Vec<Rational>, String> {
        let ends = member(cell, name)?.as_array().unwrap_or_default();
        let ends: Option<Vec<Rational>> = ends
            .iter()
            .map(|v| quantity(&text(v)?).map(|(q, _)| q))
            .collect();
        ends.filter(|e| e.len() == 2)
            .ok_or_else(|| format!("`{name}` of {CELL} is no pair of numbers"))
    };
    let (lo, hi) = (side("lo")?, side("hi")?);
    let mut b = budget();
    let mut centre = |i: usize| -> Result<Rational, String> {
        let sum = exact(lo[i].plus(&hi[i], &mut b))?;
        exact(sum.divide(&whole(2)?, &mut b))
    };
    let (v, r) = (centre(0)?, centre(1)?);
    let (half_width, unit) = design.number("/root/ports/hip_mount/xyz/1")?;
    let (ratio, _) = design.number("/limbs/of/of/chain/2/transmission/belt/ratio")?;
    let observed = exact(whole(1)?.divide(&half_width, &mut budget()))?;
    Ok(vec![
        Check::new("unit of the half-width", unit, "m"),
        Check::new("v is the centre of the cell", observed, v),
        Check::new("r is the centre of the cell", ratio, r),
        Check::new(
            "the cell has an inside",
            lo[0] < hi[0] && lo[1] < hi[1],
            true,
        ),
        Check::new("the cell is inner", member_text(cell, "status")?, "inner"),
    ])
}

fn module_equals_limb(docs: &Docs<'_>) -> Result<Vec<Check>, String> {
    let (design, module) = (docs.read(DESIGN)?, docs.read(MODULE)?);
    let limb = design.list("/limbs/of/of/chain")?;
    let body = module.list("/body/chain")?;
    let differing: Vec<String> = (0..limb.len().max(body.len()))
        .filter(|&i| limb.get(i) != body.get(i))
        .map(|i| i.to_string())
        .collect();
    let kinds: Vec<&str> = body
        .iter()
        .map(
            |link| match link.get("joint").and_then(|j| j.get("class")) {
                Some(class) => class.as_str().unwrap_or("?"),
                None if link.get("foot").is_some() => "foot",
                None => "?",
            },
        )
        .collect();
    // Each nested mirror doubles the limbs.
    let (mut limbs, mut at) = (1_u32, design.at("/limbs")?);
    while at.get("mirror").is_some() {
        limbs = limbs.saturating_mul(2);
        at = member(at, "of")?;
    }
    let (each, unit) = module.number("/contract/assumes/sink_conductance_min")?;
    let (shared, shared_unit) = design.number("/power_bus/sink/conductance")?;
    let needed = exact(whole(limbs)?.times(&each, &mut budget()))?;
    Ok(vec![
        Check::new("links that differ", joined(differing), ""),
        Check::new("links", joined(kinds), "R R R foot"),
        Check::new("limbs", limbs, 4),
        Check::new(
            "conductance that the modules assume",
            format!("{needed} {unit}"),
            format!("{shared} {shared_unit}"),
        ),
    ])
}

fn study_defaults(docs: &Docs<'_>) -> Result<Vec<Check>, String> {
    let task = docs.read(TASK)?;
    let plan = docs.read(PLAN)?;
    let id = docs.identity(TASK_ID)?;
    let mut checks = vec![
        Check::new("task of the world", docs.read(WORLD)?.text("/task")?, &id),
        Check::new("task of the plan", plan.text("/task")?, &id),
        Check::new(
            "task of the session",
            docs.read(SESSION)?.text("/task")?,
            &id,
        ),
    ];
    for name in ["type", "n", "margin", "rule", "level"] {
        checks.push(Check::new(
            &format!("{name} of the study"),
            normal(plan.at(&format!("/study/{name}"))?)?,
            normal(task.at(&format!("/study/default/{name}"))?)?,
        ));
    }
    Ok(checks)
}

fn margin(docs: &Docs<'_>) -> Result<Vec<Check>, String> {
    let (task, world) = (docs.read(TASK)?, docs.read(WORLD)?);
    let atom = world.text("/failure/binding_atom")?;
    let row = task.row("/requirements/atoms", "id", &atom)?;
    let scale = member_text(row, "scale")?;
    let (scale, unit) = quantity(&scale).ok_or_else(|| format!("the scale is `{scale}`"))?;
    let (tilt, tilt_unit) = docs.read(WORLD_INVARIANTS)?.number("/tilt")?;
    let mut b = budget();
    let left = exact(scale.minus(&tilt, &mut b))?;
    let expected = exact(left.divide(&scale, &mut b))?;
    Ok(vec![
        Check::new("binding atom", atom, "upright"),
        Check::new("unit of the tilt", tilt_unit, unit),
        Check::new("margin", world.number("/failure/margin")?.0, expected),
    ])
}

fn three_edits(docs: &Docs<'_>) -> Result<Vec<Check>, String> {
    let (task, world, session) = (docs.read(TASK)?, docs.read(WORLD)?, docs.read(SESSION)?);
    let edits = world.list("/edits")?;
    let interventions = labels(session.list("/interventions")?)?;
    let draws = task.list("/randomization/draws")?;
    let draws: BTreeSet<&str> = draws.iter().filter_map(|d| d.get("id")?.as_str()).collect();
    let (mut undone, mut undrawn) = (BTreeSet::new(), Vec::new());
    for edit in edits {
        let path = member_text(edit, "path")?;
        let from = member_text(edit, "from")?;
        // The intervention that takes the edit back: `payload.tray.fill := 0.50`.
        undone.insert(match path.strip_prefix("/payloads/") {
            Some(rest) => format!("payload.{} := {from}", rest.replace('/', ".")),
            None => format!("scene.{path} := {from}"),
        });
        let last = path.rsplit('/').next().unwrap_or_default();
        let draw = EDIT_DRAWS.iter().find(|(part, _)| *part == last);
        if draw.is_none_or(|(_, draw)| !draws.contains(draw)) {
            undrawn.push(path);
        }
    }
    Ok(vec![
        Check::new("edits", edits.len(), 3),
        Check::new(
            "interventions of the session",
            interventions.into_iter().collect::<Vec<_>>().join("; "),
            undone.into_iter().collect::<Vec<_>>().join("; "),
        ),
        Check::new(
            "edits of a quantity that the task does not draw",
            joined(undrawn),
            "",
        ),
    ])
}

fn partition_thirteen(docs: &Docs<'_>) -> Result<Vec<Check>, String> {
    let (answer, listing) = (docs.read(ANSWER)?, docs.read(LISTING)?);
    let (entry, session) = (docs.read(ENTRY_E2)?, docs.read(SESSION)?);
    // Cells of the answer with a status, and cells that the entries of one claim kind cover.
    let answered = |status: Option<&str>| -> Result<BTreeSet<String>, String> {
        let mut out = BTreeSet::new();
        for cell in answer.list("/cells")? {
            if status.is_none_or(|s| cell.get("status").and_then(JsonValue::as_str) == Some(s)) {
                out.insert(member_text(cell, "label")?);
            }
        }
        Ok(out)
    };
    let covered = |kind: &str| -> Result<BTreeSet<String>, String> {
        let mut out = BTreeSet::new();
        for row in listing.list("/entries")? {
            if member_text(row, "claim_kind")? == kind {
                let cells = member(row, "cells")?.as_array().unwrap_or_default();
                for label in labels(cells)? {
                    if !out.insert(label.clone()) {
                        return Err(format!("two entries of kind {kind} cover {label}"));
                    }
                }
            }
        }
        Ok(out)
    };
    let mut checks = vec![Check::new(
        "cells of the answer",
        answer.list("/cells")?.len(),
        13,
    )];
    for (name, kind, status) in [
        ("cells of the partition", "partition", None),
        ("cells shown to be inner", "family-inclusion", Some("inner")),
        (
            "cells shown to be excluded",
            "family-exclusion",
            Some("excluded"),
        ),
    ] {
        checks.push(Check::new(
            name,
            joined(covered(kind)?),
            joined(answered(status)?),
        ));
    }

    let mut witness = Vec::new();
    for force in answer.list("/witness/forces_n")? {
        witness.push(normal(force)?);
    }
    witness.sort();
    let vertices = entry.list("/proof/payload/forces_newton_at_v8")?;
    checks.push(Check::new("load vertices at v = 8", vertices.len(), 4));
    for (i, vertex) in vertices.iter().enumerate() {
        let mut forces = Vec::new();
        for pair in vertex.as_array().unwrap_or_default() {
            let pair = pair.as_array().unwrap_or_default();
            let printed: Vec<String> = pair.iter().filter_map(text).collect();
            let ratio = printed.join("/");
            let (force, _) = quantity(&ratio)
                .filter(|_| printed.len() == 2)
                .ok_or("a force is no pair of integers")?;
            forces.push(force.to_string());
        }
        forces.sort();
        checks.push(Check::new(
            &format!("forces at load vertex {i}, in any order"),
            joined(forces),
            joined(&witness),
        ));
    }

    let root = entry.text("/lineage/merkle_root")?;
    for (name, pointer) in [
        ("bundle of the refined answer", "/refined_answer/bundle"),
        ("bundle that `prove_bundle` wrote", "/prove_bundle/bundle"),
    ] {
        checks.push(Check::new(name, session.text(pointer)?, &root));
    }
    Ok(checks)
}

fn receipt_index(docs: &Docs<'_>) -> Result<Vec<Check>, String> {
    let (plan, listing, session) = (docs.read(PLAN)?, docs.read(LISTING)?, docs.read(SESSION)?);
    let e6 = listing.row("/entries", "entry", "e6")?;
    let mut checks = vec![
        Check::new(
            "design A of the plan",
            plan.text("/designs/A")?,
            docs.identity(DESIGN_ID)?,
        ),
        Check::new(
            "design B of the plan",
            plan.text("/designs/B")?,
            docs.identity(EDITED_DESIGN_ID)?,
        ),
    ];
    for (name, printed) in [
        ("receipt", None),
        ("index", Some("1")),
        ("alpha_i", Some("0.05/2")),
        ("units", Some("200")),
    ] {
        let listed = normal(member(e6, name)?)?;
        let observed = normal(session.at(&format!("/receipt/{name}"))?)?;
        checks.push(Check::new(
            &format!("{name} of the receipt"),
            observed,
            &listed,
        ));
        if let Some(printed) = printed {
            let printed = normal(&JsonValue::String(printed.to_owned()))?;
            checks.push(Check::new(&format!("{name} of entry e6"), listed, printed));
        }
    }
    Ok(checks)
}

fn load_path(docs: &Docs<'_>) -> Result<Vec<Check>, String> {
    let named = docs.read(ENERGY)?;
    let bodies = labels(docs.read(DESIGN_DERIVED)?.list("/bodies")?)?;
    let named = labels(named.list("/load_path")?)?;
    let unknown: Vec<&String> = named.difference(&bodies).collect();
    Ok(vec![
        Check::new("the load path names a body", !named.is_empty(), true),
        Check::new("names that are no body of the design", joined(unknown), ""),
    ])
}
