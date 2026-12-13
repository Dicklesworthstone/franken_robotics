//! Leading tests in §38.2 (N38a-03). A binding describes coverage, never a test verdict.

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::registry::toml::{self, Fields, Value};
use frob_core::testkit::registry::{Controls, KnownAnswers, Relations};

use crate::control_runner::history::resolve_review_milestone;
use crate::gates_v0::GateRegistry;
use crate::reasons::HarnessReason;
use crate::tiers::{Entry, Milestone, Tier, builtins, row_key, select::row_stem};

pub const PATH: &str = "crates/frob-conformance/registry/tier_matrix.toml";
const POINTS: &str = "crates/frob-conformance/chaos/points.toml";
const ABSENT: &str = "—";

// Independent of the data being checked. A renamed or removed subject must fail the lint.
const SUBJECTS: &[(&str, &str, &str)] = &[
    ("families-of-bodies", "§17", "GATE-PHYLUM-"),
    ("mission-queries", "§25", "GATE-AUGUR-"),
    ("adversarial-worlds", "§26", "GATE-NEMESIS-"),
    ("counterfactual-debugging", "§27", "GATE-AUTOPSY-"),
    ("calibration-against-reality", "§30", "GATE-GROUND-"),
    ("structure-and-manufacture", "§31", "GATE-FOUNDRY-"),
    ("blinded-qualification", "§24.13", "GATE-QUAL-"),
    ("clock-contract", "§20.4", "GATE-SENS-"),
    ("transactional-step", "§16.5", "GATE-KIN-"),
];

#[derive(Debug)]
pub struct Cell {
    pub subject: String,
    pub tier: Tier,
    pub statement: String,
    pub entry: String,
    pub gate: String,
    pub milestone: Milestone,
    pub owner_section: String,
}

impl Cell {
    pub fn key(&self) -> String {
        format!("{}/{}", self.subject, self.tier.code())
    }

    fn matches_gate(&self, id: &str) -> bool {
        match self.gate.strip_suffix('…') {
            Some(prefix) => id.starts_with(prefix),
            None => self.gate == id,
        }
    }

    /// Seed families use the first registered milestone. Narrowing changes both fields together.
    pub fn gate_milestone(&self, gates: &GateRegistry) -> Result<Milestone, String> {
        let Some(&(_, section, family)) = SUBJECTS.iter().find(|s| s.0 == self.subject) else {
            return Err(format!("{}: unknown subject", self.key()));
        };
        if self.owner_section != section
            || !self.gate.starts_with(family)
            || (self.gate.ends_with('…') && self.gate.strip_suffix('…') != Some(family))
        {
            return Err(format!(
                "{}: expected {section} and family {family}…",
                self.key()
            ));
        }
        gates
            .all()
            .iter()
            .filter(|g| self.matches_gate(&g.id))
            .filter_map(|g| Milestone::parse(&g.milestone))
            .min()
            .ok_or_else(|| format!("{}: unknown gate {}", self.key(), self.gate))
    }
}

fn read_cell(table: toml::Table) -> Result<Cell, String> {
    let mut f = Fields::new(table, "cell");
    let mut get = |key: &str| f.require_str(key).map_err(|e| e.to_string());
    let subject = get("subject")?;
    let tier = get("tier")?;
    let statement = get("statement")?;
    let entry = get("entry")?;
    let gate = get("gate")?;
    let milestone = get("milestone")?;
    let owner_section = get("owner_section")?;
    f.finish().map_err(|e| e.to_string())?;
    let key = format!("{subject}/{tier}");
    let tier = Tier::parse(&tier)
        .filter(|t| t.code() == tier)
        .ok_or_else(|| format!("{key}: invalid tier"))?;
    let milestone =
        Milestone::parse(&milestone).ok_or_else(|| format!("{key}: invalid milestone"))?;
    let absent = tier == Tier::G2Parity
        && matches!(subject.as_str(), "blinded-qualification" | "clock-contract");
    if (entry == ABSENT) != absent || entry.is_empty() || entry.contains(char::is_whitespace) {
        return Err(format!("{key}: invalid entry or absence"));
    }
    if statement.trim().is_empty()
        || statement.trim() == ABSENT
        || statement.contains(['\n', '\r', '\t'])
    {
        return Err(format!(
            "{key}: missing or invalid statement or absence reason"
        ));
    }
    Ok(Cell {
        subject,
        tier,
        statement,
        entry,
        gate,
        milestone,
        owner_section,
    })
}

/// Validate the entire product, including gates of cells that are not due yet.
pub fn parse(bytes: &[u8], gates: &GateRegistry) -> Result<Vec<Cell>, String> {
    let mut top = Fields::new(
        toml::parse(bytes).map_err(|e| e.with_path(PATH))?,
        "tier matrix",
    );
    let schema = top.require_str("schema").map_err(|e| e.to_string())?;
    let rows = top.require_array("cell").map_err(|e| e.to_string())?;
    top.finish().map_err(|e| e.to_string())?;
    if schema != "frob.gauntlet.tier-matrix/1" {
        return Err(format!("{PATH}: invalid schema {schema}"));
    }
    let mut cells = Vec::new();
    let mut seen = BTreeSet::new();
    for row in rows {
        let Value::Table(table) = row.value else {
            return Err(format!("{PATH}: expected [[cell]] at line {}", row.line));
        };
        let cell = read_cell(table)?;
        if !seen.insert(cell.key()) {
            return Err(format!("{}: duplicate cell", cell.key()));
        }
        let due = cell.gate_milestone(gates)?;
        if due != cell.milestone {
            return Err(format!("{}: {} requires {due}", cell.key(), cell.gate));
        }
        cells.push(cell);
    }
    for (subject, ..) in SUBJECTS {
        for tier in Tier::ALL {
            let key = format!("{subject}/{}", tier.code());
            if !seen.contains(&key) {
                return Err(format!("{PATH}: missing {key} ({} cells)", cells.len()));
            }
        }
    }
    Ok(cells)
}

/// A missing registry defers a check. A present registry with no matching row fails it.
#[derive(Default)]
pub struct Evidence {
    pub known_answers: KnownAnswers,
    relations: Option<Relations>,
    chaos: Option<BTreeSet<String>>,
}

impl Evidence {
    pub fn load(root: &Path) -> Result<Self, String> {
        let (known_answers, _) = KnownAnswers::load(root).map_err(|e| e.to_string())?;
        let (relations, present) = Relations::load(root).map_err(|e| e.to_string())?;
        if present {
            let (controls, _) = Controls::load(root).map_err(|e| e.to_string())?;
            crate::relations::validate(&relations, &controls)?;
        }
        let chaos = match fs::read(root.join(POINTS)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("{POINTS}: {e}")),
            Ok(bytes) => {
                let doc = toml::parse(&bytes).map_err(|e| e.with_path(POINTS))?;
                let points = doc
                    .get("point")
                    .and_then(Value::as_array)
                    .ok_or_else(|| format!("{POINTS}: expected [[point]]"))?;
                let mut families = BTreeSet::new();
                for point in points {
                    let family = point
                        .value
                        .as_table()
                        .and_then(|p| p.get("family"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .ok_or_else(|| {
                            format!("{POINTS}: missing family at line {}", point.line)
                        })?;
                    families.insert(family.to_owned());
                }
                Some(families)
            }
        };
        Ok(Self {
            known_answers,
            relations: present.then_some(relations),
            chaos,
        })
    }

    fn check(&self, entry: &Entry) -> Status {
        let key = row_stem(entry.id);
        let site = entry.site.as_str();
        match entry.tier {
            Tier::G1KnownAnswers => {
                if !self
                    .known_answers
                    .get(key)
                    .is_some_and(|r| r.tier == "G1" && r.sites.iter().any(|s| s == site))
                {
                    return Status::DueUnbound("missing G1 known answer at site");
                }
            }
            Tier::G3Metamorphic => {
                let Some(relations) = &self.relations else {
                    return Status::NotEvaluated;
                };
                if !relations.get(key).is_some_and(|r| {
                    r.entry == row_key(entry.id) && r.sites.iter().any(|s| s == site)
                }) {
                    return Status::DueUnbound(
                        "missing G3 relation with registered mutation at site",
                    );
                }
            }
            Tier::G4Chaos => {
                let Some(families) = &self.chaos else {
                    return Status::NotEvaluated;
                };
                let family = key.split_once(':').map_or(key, |(family, _)| family);
                if !families.contains(family) {
                    return Status::DueUnbound("missing G4 chaos family");
                }
            }
            _ => {}
        }
        Status::Bound
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Bound,
    DueUnbound(&'static str),
    NotEvaluated,
    NotYetDue,
    Absent,
}

impl Status {
    pub fn name(self) -> &'static str {
        match self {
            Self::Bound => "bound",
            Self::DueUnbound(_) => HarnessReason::DueUnbound.as_str(),
            Self::NotEvaluated => "not-evaluated",
            Self::NotYetDue => "not-yet-due",
            Self::Absent => ABSENT,
        }
    }
}

pub struct Report(pub Vec<(Cell, Status)>);

impl Report {
    /// Keep every gap in the diagnostic, including blocked checks alongside missing entries.
    pub fn require_bound(&self) -> Result<(), String> {
        let mut gaps = Vec::new();
        for (cell, status) in &self.0 {
            match status {
                Status::DueUnbound(detail) => {
                    gaps.push(HarnessReason::DueUnbound.format_failure_line(&format!(
                        "due-unbound: {} {} ({detail})",
                        cell.key(),
                        cell.entry
                    )))
                }
                Status::NotEvaluated => gaps.push(format!("not-evaluated: {}", cell.key())),
                _ => {}
            }
        }
        if gaps.is_empty() {
            Ok(())
        } else {
            Err(gaps.join("\n"))
        }
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "cell\tstatus\tmilestone\tgate\tentry\towner\tstatement")?;
        for (c, status) in &self.0 {
            writeln!(
                f,
                "{}\t{}\t{}\t{}\t{}\t{}\t{}",
                c.key(),
                status.name(),
                c.milestone,
                c.gate,
                c.entry,
                c.owner_section,
                c.statement
            )?;
        }
        Ok(())
    }
}

/// Join by full entry ID across tiers so a wrong-tier registration is distinguishable from a missing one.
pub fn evaluate(
    cells: Vec<Cell>,
    current: Milestone,
    gates: &GateRegistry,
    entries: &[Entry],
    evidence: &Evidence,
) -> Report {
    let status = |cell: &Cell| {
        if cell.entry == ABSENT {
            return Status::Absent;
        }
        if cell.milestone > current {
            return Status::NotYetDue;
        }
        let Some(entry) = entries.iter().find(|e| e.id == cell.entry) else {
            return Status::DueUnbound("missing entry");
        };
        if entry.tier != cell.tier {
            return Status::DueUnbound("wrong tier");
        }
        if entry.milestone > current {
            return Status::DueUnbound("runner entry not due");
        }
        if !entry
            .gates
            .iter()
            .any(|g| cell.matches_gate(g) && gates.get(g).is_some())
        {
            return Status::DueUnbound("gate mismatch");
        }
        evidence.check(entry)
    };
    Report(
        cells
            .into_iter()
            .map(|cell| {
                let result = status(&cell);
                (cell, result)
            })
            .collect(),
    )
}

pub fn current(root: &Path) -> Result<Report, String> {
    let gates = GateRegistry::load(root).map_err(|e| e.to_string())?;
    let milestone = resolve_review_milestone(None, &gates)?;
    let bytes = fs::read(root.join(PATH)).map_err(|e| format!("{PATH}: {e}"))?;
    let cells = parse(&bytes, &gates)?;
    let tables = builtins::all_builtin_tables().map_err(|e| e.to_string())?;
    let entries: Vec<Entry> = tables
        .values()
        .flat_map(|t| t.entries().iter().copied())
        .collect();
    Ok(evaluate(
        cells,
        milestone,
        &gates,
        &entries,
        &Evidence::load(root)?,
    ))
}
