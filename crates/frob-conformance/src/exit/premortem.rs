#![deny(unsafe_code)]

//! The two pre-mortems and the exit check `premortem` (`N41-PM`, step 9 of the exit runner).
//!
//! `registries/premortem.toml` holds the stories of a failed program, each linked to the risk rows that
//! carry its mitigation, and the reasons for which the ten-fold claim could fail while every gate is
//! green. At an exit [`read`] prints for each story whether one of its rows fired, and for each reason
//! that can be read by then the measured value of its signal. A readable reason that is adverse, or that
//! nobody has read, blocks the exit until it is answered in writing in
//! `docs/delivery/exits/<Mn>/premortem-readings.toml`. Determinism class D0.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use frob_core::json::{Limits, admit};
use frob_core::registry::toml::{self, Fields, Spanned, Table, Value};

use super::open::Milestone;
use super::review::{AttachedCheckPayload, CheckBlock, CheckWarning};
use super::risks::{self, RISK_REVIEW_SCHEMA};
use crate::gates_v0::{GATES_PATH, GatePart, GateRegistry};
use crate::reasons::HarnessReason;

/// Repository-relative path of the register.
pub const PREMORTEM_PATH: &str = "registries/premortem.toml";
/// Schema header of the register.
pub const PREMORTEM_SCHEMA: &str = "frob.premortem/1";
/// Schema header of the readings that an exit reviewer writes.
pub const READINGS_SCHEMA: &str = "frob.premortemreadings/1";
/// Identifier of the check in `scripts/exit/checks.toml`.
pub const CHECK_ID: &str = "premortem";
/// The stories and reasons the register started with. Rows are appended, never removed.
pub const FIRST_STORIES: usize = 27;
pub const FIRST_REASONS: usize = 6;

const USAGE: &str = "usage: premortem read <M0..M8> [--root <dir>] [--json]";

/// A register, a readings file or a risk review that does not load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PremortemError {
    pub file: String,
    pub message: String,
}

impl PremortemError {
    fn new(file: &str, message: impl fmt::Display) -> Self {
        Self {
            file: file.to_owned(),
            message: message.to_string(),
        }
    }
}

impl fmt::Display for PremortemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.file, self.message)
    }
}

impl std::error::Error for PremortemError {}

/// Which part of the program a story is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cluster {
    /// Carried over from the previous version of the plan; it has no common statement.
    Carried,
    Thesis,
    Evidence,
    Program,
}

impl Cluster {
    pub const ALL: [Self; 4] = [Self::Carried, Self::Thesis, Self::Evidence, Self::Program];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Carried => "carried",
            Self::Thesis => "thesis",
            Self::Evidence => "evidence",
            Self::Program => "program",
        }
    }
}

/// One failure story.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Story {
    pub n: usize,
    pub cluster: Cluster,
    pub story: String,
    pub signal: String,
    pub countermeasure: String,
    pub residual: String,
    /// Rows of the risk register that carry its mitigation.
    pub risks: Vec<String>,
    /// Why it can no longer happen.
    pub retired: Option<String>,
}

/// How the signal of an outcome reason is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadBy {
    /// The signal is a missing measurement: adverse until one of the gates has a record.
    Record,
    /// The exit reviewer compares the measured value with the signal.
    Reviewer,
}

/// One reason for which the claim could fail while every gate is green.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutcomeReason {
    pub rank: usize,
    pub reason: String,
    pub signal: String,
    pub answer: String,
    pub first_readable: Milestone,
    pub note: Option<String>,
    pub read: ReadBy,
    /// Gates whose record holds the measurement.
    pub gates: Vec<String>,
    /// While this earlier reason is adverse there is nothing to read here.
    pub waits_for: Option<usize>,
}

/// The loaded register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Premortem {
    /// One sentence for each cluster but `carried`.
    pub clusters: BTreeMap<Cluster, String>,
    pub stories: Vec<Story>,
    pub reasons: Vec<OutcomeReason>,
}

fn sub_table(sp: Spanned<Value>, what: &str) -> Result<Table, String> {
    match sp.value {
        Value::Table(t) => Ok(t),
        other => Err(format!("{what} is a {}, not a table", other.type_name())),
    }
}

/// Take a string that may not be blank.
fn words(f: &mut Fields, key: &str, what: &str) -> Result<String, String> {
    let text = f.require_str(key).map_err(|e| e.to_string())?;
    if text.trim().is_empty() {
        return Err(f.fail(format!("{what}: `{key}` is empty")));
    }
    Ok(text)
}

fn strings(f: &mut Fields, key: &str, what: &str) -> Result<Vec<String>, String> {
    let items = f.require_array(key).map_err(|e| e.to_string())?;
    let mut out: Vec<String> = Vec::with_capacity(items.len());
    for sp in items {
        match sp.value {
            Value::Str(s) if !out.contains(&s) => out.push(s),
            Value::Str(s) => return Err(f.fail(format!("{what}: `{key}` names {s} twice"))),
            other => {
                let kind = other.type_name();
                return Err(f.fail(format!("{what}: `{key}` holds a {kind}, not a string")));
            }
        }
    }
    Ok(out)
}

/// Rows are numbered 1, 2, 3 and so on in the order of the file.
fn number(f: &mut Fields, key: &str, i: usize, what: &str) -> Result<usize, String> {
    let n = f.require_int(key).map_err(|e| e.to_string())?;
    if usize::try_from(n) == Ok(i + 1) {
        Ok(i + 1)
    } else {
        Err(f.fail(format!("{what} has the number {n}, not {}", i + 1)))
    }
}

fn parse_story(i: usize, sp: Spanned<Value>) -> Result<Story, String> {
    let what = format!("story {}", i + 1);
    let mut f = Fields::new(sub_table(sp, &what)?, what.as_str());
    let n = number(&mut f, "n", i, &what)?;
    let raw = words(&mut f, "cluster", &what)?;
    let Some(cluster) = Cluster::ALL.into_iter().find(|c| c.as_str() == raw) else {
        return Err(f.fail(format!("{what}: unknown cluster `{raw}`")));
    };
    let story = Story {
        n,
        cluster,
        story: words(&mut f, "story", &what)?,
        signal: words(&mut f, "signal", &what)?,
        countermeasure: words(&mut f, "countermeasure", &what)?,
        residual: words(&mut f, "residual", &what)?,
        risks: strings(&mut f, "risks", &what)?,
        retired: f.opt_str("retired").map_err(|e| e.to_string())?,
    };
    f.finish().map_err(|e| e.to_string())?;
    if story.risks.is_empty() {
        return Err(format!("{what} names no row of the risk register"));
    }
    Ok(story)
}

fn parse_reason(i: usize, sp: Spanned<Value>) -> Result<OutcomeReason, String> {
    let what = format!("outcome reason {}", i + 1);
    let mut f = Fields::new(sub_table(sp, &what)?, what.as_str());
    let rank = number(&mut f, "rank", i, &what)?;
    let first = words(&mut f, "first_readable", &what)?;
    let Some(first_readable) = Milestone::parse(&first) else {
        return Err(f.fail(format!("{what}: `first_readable` is `{first}`, not M0..M8")));
    };
    let read = match words(&mut f, "read", &what)?.as_str() {
        "record" => ReadBy::Record,
        "reviewer" => ReadBy::Reviewer,
        other => return Err(f.fail(format!("{what}: `read` is `{other}`"))),
    };
    let waits_for = f.opt_int("waits_for").map_err(|e| e.to_string())?;
    let out = OutcomeReason {
        rank,
        reason: words(&mut f, "reason", &what)?,
        signal: words(&mut f, "signal", &what)?,
        answer: words(&mut f, "answer", &what)?,
        first_readable,
        note: f.opt_str("note").map_err(|e| e.to_string())?,
        read,
        gates: strings(&mut f, "gates", &what)?,
        waits_for: waits_for.and_then(|n| usize::try_from(n).ok()),
    };
    f.finish().map_err(|e| e.to_string())?;
    if read == ReadBy::Record && out.gates.is_empty() {
        return Err(format!("{what} is read from a record and names no gate"));
    }
    if waits_for.is_some() && !out.waits_for.is_some_and(|n| (1..rank).contains(&n)) {
        return Err(format!("{what} can only wait for an earlier reason"));
    }
    Ok(out)
}

impl Premortem {
    /// Parse the register without looking at the risk and gate registers.
    pub fn parse(bytes: &[u8]) -> Result<Self, PremortemError> {
        Self::parse_rows(bytes).map_err(|e| PremortemError::new(PREMORTEM_PATH, e))
    }

    fn parse_rows(bytes: &[u8]) -> Result<Self, String> {
        let text = |e: toml::TomlError| e.to_string();
        let mut top = Fields::new(toml::parse(bytes).map_err(text)?, "premortem");
        let schema = top.require_str("schema").map_err(|e| e.to_string())?;
        if schema != PREMORTEM_SCHEMA {
            return Err(top.fail(format!("schema is `{schema}`, not `{PREMORTEM_SCHEMA}`")));
        }
        let statements = top.require_table("clusters").map_err(|e| e.to_string())?;
        let stories = top.require_array("story").map_err(|e| e.to_string())?;
        let reasons = top.require_array("outcome_reason");
        let reasons = reasons.map_err(|e| e.to_string())?;
        top.finish().map_err(|e| e.to_string())?;

        let mut f = Fields::new(statements, "clusters");
        let mut clusters = BTreeMap::new();
        for cluster in [Cluster::Thesis, Cluster::Evidence, Cluster::Program] {
            clusters.insert(cluster, words(&mut f, cluster.as_str(), "clusters")?);
        }
        f.finish().map_err(|e| e.to_string())?;

        let mut out = Self {
            clusters,
            stories: Vec::with_capacity(stories.len()),
            reasons: Vec::with_capacity(reasons.len()),
        };
        for (i, sp) in stories.into_iter().enumerate() {
            out.stories.push(parse_story(i, sp)?);
        }
        for (i, sp) in reasons.into_iter().enumerate() {
            out.reasons.push(parse_reason(i, sp)?);
        }
        for (what, have, first) in [
            ("stories", out.stories.len(), FIRST_STORIES),
            ("outcome reasons", out.reasons.len(), FIRST_REASONS),
        ] {
            if have < first {
                return Err(format!(
                    "{have} {what}, and none of the first {first} may go"
                ));
            }
        }
        Ok(out)
    }

    /// Load the register at `root` and resolve every risk row and gate it names.
    pub fn load(root: &Path) -> Result<Self, PremortemError> {
        let out = Self::parse(&read_file(root, PREMORTEM_PATH)?)?;
        let register =
            risks::load_register(root).map_err(|e| PremortemError::new(risks::RISKS_PATH, e))?;
        let known: BTreeSet<&str> = register.rows.iter().map(|r| r.id.as_str()).collect();
        for story in &out.stories {
            if let Some(id) = story.risks.iter().find(|id| !known.contains(id.as_str())) {
                let message = format!("story {} names {id}, which is not a risk row", story.n);
                return Err(PremortemError::new(PREMORTEM_PATH, message));
            }
        }
        let gates = load_gates(root)?;
        for reason in &out.reasons {
            if let Some(id) = reason.gates.iter().find(|id| gates.get(id).is_none()) {
                let message = format!(
                    "outcome reason {} names {id}, which is no gate",
                    reason.rank
                );
                return Err(PremortemError::new(PREMORTEM_PATH, message));
            }
        }
        Ok(out)
    }
}

fn read_file(root: &Path, rel: &str) -> Result<Vec<u8>, PremortemError> {
    fs::read(root.join(rel)).map_err(|e| PremortemError::new(rel, e))
}

fn load_gates(root: &Path) -> Result<GateRegistry, PremortemError> {
    GateRegistry::load(root).map_err(|e| PremortemError::new(GATES_PATH, e))
}

/// Where the reviewer of an exit writes readings and answers.
#[must_use]
pub fn readings_path(exit: Milestone) -> String {
    format!(
        "docs/delivery/exits/{}/premortem-readings.toml",
        exit.as_str()
    )
}

/// What an exit reviewer wrote about one outcome reason.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reading {
    /// The measured value, its artifact, and whether it is adverse. Absent for a reason that is read
    /// from a record.
    pub observed: Option<(String, String, bool)>,
    /// The written answer to an adverse reason.
    pub answer: Option<String>,
}

/// Parse a readings file for the reasons that can be read at `exit`.
pub fn parse_readings(
    bytes: &[u8],
    register: &Premortem,
    exit: Milestone,
) -> Result<BTreeMap<usize, Reading>, String> {
    let mut top = Fields::new(toml::parse(bytes).map_err(|e| e.to_string())?, "readings");
    let schema = top.require_str("schema").map_err(|e| e.to_string())?;
    if schema != READINGS_SCHEMA {
        return Err(top.fail(format!("schema is `{schema}`, not `{READINGS_SCHEMA}`")));
    }
    let rows = top.require_array("reading").map_err(|e| e.to_string())?;
    top.finish().map_err(|e| e.to_string())?;

    let mut out = BTreeMap::new();
    for (i, sp) in rows.into_iter().enumerate() {
        let what = format!("reading {}", i + 1);
        let mut f = Fields::new(sub_table(sp, &what)?, what.as_str());
        let rank = f.require_int("rank").map_err(|e| e.to_string())?;
        let filled = |s: Option<String>| s.filter(|s| !s.trim().is_empty());
        let observed = filled(f.opt_str("observed").map_err(|e| e.to_string())?);
        let artifact = filled(f.opt_str("artifact").map_err(|e| e.to_string())?);
        let adverse = f.opt_bool("adverse").map_err(|e| e.to_string())?;
        let answer = filled(f.opt_str("answer").map_err(|e| e.to_string())?);
        f.finish().map_err(|e| e.to_string())?;

        let reason = register
            .reasons
            .iter()
            .find(|r| usize::try_from(rank) == Ok(r.rank));
        let Some(reason) = reason.filter(|r| r.first_readable <= exit) else {
            return Err(format!(
                "{what}: reason {rank} is not read at {}",
                exit.as_str()
            ));
        };
        let observed = match (reason.read, observed, artifact, adverse) {
            (ReadBy::Record, None, None, None) => None,
            (ReadBy::Record, ..) => {
                return Err(format!(
                    "{what}: reason {rank} is read from the gate register; only `answer` is written here"
                ));
            }
            (ReadBy::Reviewer, Some(value), Some(artifact), Some(adverse)) => {
                Some((value, artifact, adverse))
            }
            (ReadBy::Reviewer, ..) => {
                return Err(format!(
                    "{what}: reason {rank} needs `observed`, `artifact` and `adverse`"
                ));
            }
        };
        if out
            .insert(reason.rank, Reading { observed, answer })
            .is_some()
        {
            return Err(format!("{what}: reason {rank} is read twice"));
        }
    }
    Ok(out)
}

/// The state of one outcome reason at an exit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// It cannot be read before a later exit.
    NotReadable,
    /// It waits for an earlier reason that is adverse.
    Waits(usize),
    /// Its signal was read and is not adverse.
    Clear,
    /// Its signal is adverse, or nobody has read it.
    Adverse,
}

/// One outcome reason as an exit reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReasonReading {
    pub rank: usize,
    pub state: State,
    pub observed: String,
    pub artifact: String,
    pub answer: Option<String>,
}

/// The last part with a measured value of the gates that hold a measurement, up to `exit`.
fn recorded<'a>(
    gates: &'a GateRegistry,
    reason: &OutcomeReason,
    exit: Milestone,
) -> Option<(&'a str, &'a GatePart)> {
    let rows = reason.gates.iter().filter_map(|id| gates.get(id));
    rows.flat_map(|row| row.parts.iter().map(move |part| (row.id.as_str(), part)))
        .filter(|(_, part)| !part.measured.trim().is_empty())
        .filter(|(_, part)| Milestone::parse(&part.milestone).is_some_and(|m| m <= exit))
        .max_by_key(|(_, part)| Milestone::parse(&part.milestone))
}

/// Read the outcome reasons at `exit`.
#[must_use]
pub fn read_reasons(
    register: &Premortem,
    gates: &GateRegistry,
    readings: &BTreeMap<usize, Reading>,
    exit: Milestone,
) -> Vec<ReasonReading> {
    let mut out: Vec<ReasonReading> = Vec::with_capacity(register.reasons.len());
    for reason in &register.reasons {
        let given = readings.get(&reason.rank).cloned().unwrap_or_default();
        let record = recorded(gates, reason, exit);
        let waits = reason.waits_for.filter(|n| {
            let earlier = out.iter().find(|r| r.rank == *n);
            earlier.is_some_and(|r| r.state == State::Adverse) && given.observed.is_none()
        });
        let from_record = |(id, part): (&str, &GatePart)| {
            let artifact = if part.evidence.is_empty() {
                format!("{id} in {GATES_PATH}")
            } else {
                part.evidence.join(", ")
            };
            (format!("{id}: {}", part.measured), artifact)
        };
        let (state, observed, artifact) = if reason.first_readable > exit {
            (State::NotReadable, String::new(), String::new())
        } else if let Some(n) = waits {
            (State::Waits(n), String::new(), String::new())
        } else if let Some((observed, artifact, adverse)) = given.observed {
            let state = if adverse {
                State::Adverse
            } else {
                State::Clear
            };
            (state, observed, artifact)
        } else {
            match (reason.read, record.map(from_record)) {
                (ReadBy::Record, Some((observed, artifact))) => (State::Clear, observed, artifact),
                (ReadBy::Reviewer, Some((observed, artifact))) => {
                    (State::Adverse, format!("not read; {observed}"), artifact)
                }
                (ReadBy::Record, None) => {
                    let none = format!("no measurement on record in {}", reason.gates.join(" or "));
                    (State::Adverse, none, String::new())
                }
                (ReadBy::Reviewer, None) => (State::Adverse, "not read".to_owned(), String::new()),
            }
        };
        out.push(ReasonReading {
            rank: reason.rank,
            state,
            observed,
            artifact,
            answer: given.answer,
        });
    }
    out
}

/// The rows of the risk register that fired, and those that nobody read, at the last risk review of an exit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fired {
    pub fired: BTreeSet<String>,
    pub unread: BTreeSet<String>,
}

fn load_fired(root: &Path, exit: Milestone) -> Result<Option<Fired>, PremortemError> {
    let rel = format!("docs/delivery/exits/{}/risk-review.json", exit.as_str());
    if !root.join(&rel).exists() {
        return Ok(None);
    }
    let bytes = read_file(root, &rel)?;
    let bad = |e: &dyn fmt::Display| PremortemError::new(&rel, e);
    let doc = admit(&bytes, &Limits::default()).map_err(|e| bad(&e))?;
    let top = doc.value();
    if top.get("schema").and_then(|v| v.as_str()) != Some(RISK_REVIEW_SCHEMA) {
        return Err(bad(&format!("the schema is not `{RISK_REVIEW_SCHEMA}`")));
    }
    let entries = top.get("entries").and_then(|v| v.as_array());
    let mut out = Fired::default();
    for entry in entries.ok_or_else(|| bad(&"no `entries`"))? {
        let field = |key: &str| {
            let value = entry.get(key).and_then(|v| v.as_str());
            value.ok_or_else(|| bad(&format!("an entry has no `{key}`")))
        };
        let id = field("id")?.to_owned();
        match field("fired")? {
            "yes" => out.fired.insert(id),
            "missing" => out.unread.insert(id),
            _ => false,
        };
    }
    Ok(Some(out))
}

fn cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

fn stories_section(register: &Premortem, review: Option<&Fired>) -> String {
    let none = Fired::default();
    let rows = review.unwrap_or(&none);
    let hits = |story: &Story, set: &BTreeSet<String>| {
        let ids: Vec<&str> = story.risks.iter().map(String::as_str).collect();
        let hit: Vec<&str> = ids.into_iter().filter(|id| set.contains(*id)).collect();
        hit.join(", ")
    };
    let fired = register.stories.iter();
    let fired = fired.filter(|s| !hits(s, &rows.fired).is_empty()).count();
    let mut out = format!(
        "**Failure stories:** {fired} of {} have a register row that fired.\n",
        register.stories.len()
    );
    for cluster in Cluster::ALL {
        out.push_str(&match register.clusters.get(&cluster) {
            Some(statement) => format!("\n_{}_: {statement}\n\n", cluster.as_str()),
            None => format!("\n_{}_\n\n", cluster.as_str()),
        });
        out.push_str("| # | Story | Register rows | Reading |\n|---|---|---|---|\n");
        for story in register.stories.iter().filter(|s| s.cluster == cluster) {
            let (fired, unread) = (hits(story, &rows.fired), hits(story, &rows.unread));
            let reading = match (&story.retired, review) {
                (Some(why), _) => format!("retired: {why}"),
                (None, None) => "no risk review at this exit".to_owned(),
                (None, Some(_)) if !fired.is_empty() => format!("fired: {fired}"),
                (None, Some(_)) if !unread.is_empty() => format!("not read: {unread}"),
                (None, Some(_)) => "no row fired".to_owned(),
            };
            out.push_str(&format!(
                "| {} | {} | {} | {} |\n",
                story.n,
                cell(&story.story),
                story.risks.join(", "),
                cell(&reading)
            ));
        }
    }
    out
}

/// The reading of both tables at one exit.
///
/// An error means that a register or a file did not load: the runner records the check as not run.
pub fn read(root: &Path, exit: Milestone) -> Result<AttachedCheckPayload, PremortemError> {
    let register = Premortem::load(root)?;
    let rel = readings_path(exit);
    let readings = if root.join(&rel).exists() {
        parse_readings(&read_file(root, &rel)?, &register, exit)
            .map_err(|e| PremortemError::new(&rel, e))?
    } else {
        BTreeMap::new()
    };
    let review = load_fired(root, exit)?;

    let (mut blocks, mut warnings) = (Vec::new(), Vec::new());
    let mut table =
        "| Rank | Reason | Signal | Reading | Artifact | Answer |\n|---|---|---|---|---|---|\n"
            .to_owned();
    let all = read_reasons(&register, &load_gates(root)?, &readings, exit);
    let adverse = all.iter().filter(|r| r.state == State::Adverse).count();
    for (reason, reading) in register.reasons.iter().zip(&all) {
        let id = format!("reason-{}", reason.rank);
        let shown = match &reading.state {
            State::NotReadable => format!("not readable before {}", reason.first_readable.as_str()),
            State::Waits(n) => format!("waits for reason {n}"),
            State::Clear => format!("clear: {}", reading.observed),
            State::Adverse => format!("adverse: {}", reading.observed),
        };
        let answer = reading.answer.as_deref();
        match (&reading.state, answer) {
            (State::Adverse, Some(answer)) => warnings.push(CheckWarning {
                id,
                text: format!(
                    "reason {} is adverse ({}) and answered: {answer}",
                    reason.rank, reading.observed
                ),
            }),
            (State::Adverse, None) => blocks.push(CheckBlock {
                id,
                reason: format!(
                    "{}: reason {}, signal: {}; {}. Answer it in {rel}, or record the measurement",
                    HarnessReason::PremortemWarningUnanswered.as_str(),
                    reason.rank,
                    reason.signal,
                    reading.observed
                ),
            }),
            _ => {}
        }
        table.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            reason.rank,
            cell(&reason.reason),
            cell(&reason.signal),
            cell(&shown),
            cell(&reading.artifact),
            cell(answer.unwrap_or(""))
        ));
    }
    if review.is_none() {
        warnings.push(CheckWarning {
            id: "risk-review".to_owned(),
            text: format!(
                "no risk review of {} is on record, so no story could be read",
                exit.as_str()
            ),
        });
    }
    Ok(AttachedCheckPayload {
        check: CHECK_ID.to_owned(),
        milestone: exit.as_str().to_owned(),
        section: format!(
            "**Outcome-level warnings:** {adverse} adverse, {} without a written answer.\n\n{table}\n{}",
            blocks.len(),
            stories_section(&register, review.as_ref())
        ),
        blocks,
        warnings,
    })
}

/// The example `premortem`. Exit code 0 whenever the check ran, whatever it found.
pub fn run_cli<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let (exit, root, json) = parse_args(args).map_err(|e| {
        let _ = writeln!(stderr, "premortem: {e}\n{USAGE}");
        2_u8
    })?;
    let mut failed = |e: &dyn fmt::Display| {
        let _ = writeln!(stderr, "premortem: {e}");
        1_u8
    };
    let payload = read(&root, exit).map_err(|e| failed(&e))?;
    let text = if json {
        payload.to_canonical_json().map_err(|e| failed(&e))?
    } else {
        let blocks = payload.blocks.iter();
        let blocks: String = blocks
            .map(|b| format!("BLOCK {}: {}\n", b.id, b.reason))
            .collect();
        format!("{}\n{blocks}", payload.section)
    };
    writeln!(stdout, "{}", text.trim_end()).map_err(|e| failed(&e))
}

fn parse_args(args: &[String]) -> Result<(Milestone, PathBuf, bool), String> {
    let mut it = args.iter().map(String::as_str);
    if it.next() != Some("read") {
        return Err("the only subcommand is `read`".to_owned());
    }
    let raw = it.next().unwrap_or("");
    let exit = Milestone::parse(raw).ok_or_else(|| format!("`{raw}` is not one of M0..M8"))?;
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut root = here.ancestors().nth(2).unwrap_or(here).to_path_buf();
    let mut json = false;
    while let Some(arg) = it.next() {
        match arg {
            "--json" => json = true,
            "--root" => root = PathBuf::from(it.next().ok_or("`--root` has no value")?),
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    Ok((exit, root, json))
}
