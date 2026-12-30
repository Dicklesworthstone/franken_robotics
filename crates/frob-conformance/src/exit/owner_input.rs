#![deny(unsafe_code)]

//! The owner-input calendar (`N40-35`, §42.1, §42.2, §43.3 to §43.11): which open question is put
//! to the project owner at which milestone, and what every exit reads from that.
//!
//! The calendar is the `[[owner_input]]` table of `registries/open.toml`. It is a view of the
//! question register and not a second one: a row names its question and says what is asked and what
//! the default costs, while the default, its effect, the gates it blocks and the deadline are read
//! from the question's own `[[open]]` row. Only an input without an identifier (`input: …`) carries
//! a default of its own.
//!
//! The exit check `owner-calendar` (`open_questions calendar <Mn>`, step 10 of the exit runner)
//! blocks on a question whose deadline passed in silence and on a recorded result that claims what
//! a default removed. It names the default behind a gate that did not run, and prints the questions
//! of the next milestone.
//!
//! Determinism class D0; library functions print nothing (rule L-7).

use std::collections::BTreeSet;
use std::path::Path;

use frob_core::registry::toml::{Fields, Spanned, Table, Value};

use crate::exit::fallback_exits::{is_cpu_tier_token, is_device_tier_token};
use crate::exit::open::{
    self, Deadline, DefaultEffect, DueReading, DueReport, LoadOptions, Milestone, OPEN_PATH,
    OpenLoadError, OpenQuestionRow, OpenRegister, OpenStatus,
};
use crate::exit::query::CapabilityRemovedEntry;
use crate::exit::review::{AttachedCheckPayload, CheckBlock, CheckWarning};
use crate::gates_v0::GATES_PATH;
use crate::reasons::HarnessReason;
use crate::register::row::{Claim, Status};
use crate::register::validate::{GateRow, Part, Register, parse_register_bytes};

/// Identifier of the attached exit check.
pub const CHECK_ID: &str = "owner-calendar";

/// Loader rule that the calendar adds to the nine of the question register.
pub const CALENDAR_RULE: u8 = 10;

/// Start of a `question` that names an input without an identifier.
const INPUT_PREFIX: &str = "input:";

/// Owner whose open questions must stand in the calendar at or before their deadline.
const OWNER: &str = "Owner";

/// Fields that belong to a question's `[[open]]` row and are never copied into the calendar.
const OWNED_BY_THE_QUESTION: &[&str] = &[
    "default",
    "default_effect",
    "blocks",
    "deadline",
    "asked_at",
    "owner",
    "decided_by",
    "decision_bead",
    "status",
    "adr",
];

/// Questions whose default leaves the gates in `blocks` without the run they need, so that a pass
/// of such a gate contradicts the default: the compute envelopes and the family policies.
/// `OPEN-TENFOLD-4` is not one of them, because the partial gate is met by a record (`N41-15`).
const DEFAULT_LEAVES_GATES_UNRUN: &[&str] = &["OPEN-SPARK-2", "OPEN-PHYLUM-3", "OPEN-CORTEX-1"];

/// What one calendar row asks about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    /// A question of the register; everything else about it is read from its `[[open]]` row.
    Question(String),
    /// An input that a milestone asks for and that has no question identifier.
    Input {
        text: String,
        default: String,
        blocks: Vec<String>,
    },
}

/// One `[[owner_input]]` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerInputRow {
    /// The milestone whose owner-input line lists the row: an answer is wanted at its exit.
    pub milestone: Milestone,
    pub subject: Subject,
    /// What the owner is asked.
    pub ask: String,
    /// What the default costs if the question stays undecided.
    pub cost_of_default: String,
    /// Rows of one milestone with the same non-empty name are put to the owner as one page.
    pub page: String,
}

impl OwnerInputRow {
    /// Identifier of the question, or `None` for an input without one.
    #[must_use]
    pub fn question_id(&self) -> Option<&str> {
        match &self.subject {
            Subject::Question(id) => Some(id),
            Subject::Input { .. } => None,
        }
    }

    /// The value of the row's `question` field.
    #[must_use]
    pub fn question(&self) -> String {
        match &self.subject {
            Subject::Question(id) => id.clone(),
            Subject::Input { text, .. } => format!("{INPUT_PREFIX} {text}"),
        }
    }

    /// The default in force while the row is undecided, read from the question's own row.
    #[must_use]
    pub fn default_text<'a>(&'a self, reg: &'a OpenRegister) -> &'a str {
        match &self.subject {
            Subject::Question(id) => reg.resolve(id).map_or("", |row| row.default.as_str()),
            Subject::Input { default, .. } => default,
        }
    }
}

fn broken(file: &str, row: Option<&str>, message: impl Into<String>) -> OpenLoadError {
    OpenLoadError::new(
        file,
        row,
        CALENDAR_RULE,
        HarnessReason::OpenRuleBroken,
        message,
    )
}

/// Parse the `[[owner_input]]` array.
pub(crate) fn parse_rows(
    raw: Vec<Spanned<Value>>,
    file: &str,
) -> Result<Vec<OwnerInputRow>, OpenLoadError> {
    raw.into_iter()
        .enumerate()
        .map(|(pos, item)| match item.value {
            Value::Table(table) => parse_row(table, file, pos),
            other => Err(broken(
                file,
                None,
                format!(
                    "owner_input[{pos}]: expected table, found {}",
                    other.type_name()
                ),
            )),
        })
        .collect()
}

fn parse_row(table: Table, file: &str, pos: usize) -> Result<OwnerInputRow, OpenLoadError> {
    let mut f = Fields::new(table, format!("owner_input[{pos}]"));
    let toml_err = |e: frob_core::registry::toml::TomlError| broken(file, None, e.to_string());

    let question = f.require_str("question").map_err(toml_err)?;
    let milestone = f.require_str("milestone").map_err(toml_err)?;
    let ask = f.require_str("ask").map_err(toml_err)?;
    let cost_of_default = f.require_str("cost_of_default").map_err(toml_err)?;
    let page = f.opt_str("page").map_err(toml_err)?.unwrap_or_default();
    let row_err = |message: String| broken(file, Some(&question), message);

    let Some(milestone) = Milestone::parse(&milestone) else {
        return Err(f.fail(row_err(format!(
            "invalid milestone `{milestone}` (expected M0..M8)"
        ))));
    };
    if ask.trim().is_empty() || cost_of_default.trim().is_empty() {
        return Err(f.fail(row_err(
            "`ask` and `cost_of_default` must both say something".to_owned(),
        )));
    }

    let subject = if let Some(text) = question.strip_prefix(INPUT_PREFIX) {
        let text = text.trim().to_owned();
        let default = f.require_str("default").map_err(toml_err)?;
        if text.is_empty() || default.trim().is_empty() {
            return Err(f.fail(row_err(
                "an `input:` row names its input and carries its own `default`".to_owned(),
            )));
        }
        let mut blocks = Vec::new();
        for item in f.opt_array("blocks").map_err(toml_err)?.unwrap_or_default() {
            let Value::Str(gate) = item.value else {
                return Err(f.fail(row_err("`blocks` holds strings only".to_owned())));
            };
            blocks.push(gate);
        }
        Subject::Input {
            text,
            default,
            blocks,
        }
    } else {
        for &field in OWNED_BY_THE_QUESTION {
            if f.take(field).is_some() {
                return Err(f.fail(row_err(format!(
                    "the calendar copies `{field}`, which the question's `[[open]]` row owns"
                ))));
            }
        }
        Subject::Question(question.clone())
    };
    f.finish().map_err(|e| row_err(e.to_string()))?;

    Ok(OwnerInputRow {
        milestone,
        subject,
        ask,
        cost_of_default,
        page,
    })
}

/// Check the parsed calendar against the questions of the same register: every row names a question
/// that exists, no milestone lists a question twice, and every open question of the owner stands in
/// the calendar at or before its deadline (clause (e)).
pub(crate) fn validate_calendar(reg: &OpenRegister, file: &str) -> Result<(), OpenLoadError> {
    let mut seen = BTreeSet::new();
    for row in &reg.owner_input {
        let question = row.question();
        if let Some(id) = row.question_id()
            && !reg.id_to_index.contains_key(id)
        {
            return Err(broken(
                file,
                Some(id),
                "the calendar names an identifier that has no `[[open]]` row",
            ));
        }
        if !seen.insert((row.milestone, question.clone())) {
            return Err(broken(
                file,
                Some(&question),
                format!("listed twice in the owner input of {}", row.milestone),
            ));
        }
    }

    for question in &reg.rows {
        let Deadline::Milestone(deadline) = question.deadline else {
            continue;
        };
        if question.owner != OWNER || question.status != OpenStatus::Open {
            continue;
        }
        let first = reg
            .owner_input
            .iter()
            .filter(|row| row.question_id() == Some(question.id.as_str()))
            .map(|row| row.milestone)
            .min();
        if first.is_none_or(|m| m > deadline) {
            let found = first.map_or_else(
                || "it has no `[[owner_input]]` row".to_owned(),
                |m| format!("its first `[[owner_input]]` row is at {m}"),
            );
            return Err(broken(
                file,
                Some(&question.id),
                format!(
                    "an open question of the owner must be put to the owner at or before its deadline {deadline}: {found}"
                ),
            ));
        }
    }
    Ok(())
}

/// Render the calendar in the strict TOML subset, in the order it was read.
#[must_use]
pub(crate) fn render_rows_toml(rows: &[OwnerInputRow]) -> String {
    let mut out = String::new();
    for row in rows {
        out.push_str("\n[[owner_input]]\n");
        let mut push = |key: &str, value: &str| {
            out.push_str(&format!("{key} = {}\n", open::toml_quote(value)));
        };
        push("milestone", row.milestone.as_str());
        push("question", &row.question());
        if !row.page.is_empty() {
            push("page", &row.page);
        }
        push("ask", &row.ask);
        push("cost_of_default", &row.cost_of_default);
        if let Subject::Input {
            default, blocks, ..
        } = &row.subject
        {
            push("default", default);
            if !blocks.is_empty() {
                out.push_str(&format!("blocks = {}\n", open::toml_str_array(blocks)));
            }
        }
    }
    out
}

/// The rows of one milestone, grouped into the pages they are put to the owner on.
#[must_use]
pub fn pages(reg: &OpenRegister, milestone: Milestone) -> Vec<Vec<&OwnerInputRow>> {
    let mut out: Vec<Vec<&OwnerInputRow>> = Vec::new();
    for row in reg.owner_input.iter().filter(|r| r.milestone == milestone) {
        let page = out
            .iter_mut()
            .find(|page| !row.page.is_empty() && page[0].page == row.page);
        match page {
            Some(page) => page.push(row),
            None => out.push(vec![row]),
        }
    }
    out
}

/// The calendar as it is printed in `docs/delivery/open-questions.md`: one table row per page, with
/// the default of every question read from its own row.
#[must_use]
pub fn render_calendar_markdown(reg: &OpenRegister) -> String {
    if reg.owner_input.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "## Owner-input calendar\n\n\
         An answer is wanted at the exit of the milestone in the first column; the exit before it prints the row \
         as \"asked now\". Defaults are read from the questions above.\n\n\
         | Owner input of | Asked | Default if undecided | What the default costs |\n\
         |---|---|---|---|\n",
    );
    for milestone in Milestone::ALL {
        for page in pages(reg, milestone) {
            let cell = |text: &dyn Fn(&OwnerInputRow) -> String| {
                let parts: Vec<String> = page
                    .iter()
                    .map(|row| open::escape_md_cell(&text(row)))
                    .collect();
                parts.join("<br>")
            };
            let named = |row: &OwnerInputRow, text: &str| match row.question_id() {
                Some(id) if page.len() > 1 => format!("{id}: {text}"),
                _ => text.to_owned(),
            };
            out.push_str(&format!(
                "| {milestone} | {} | {} | {} |\n",
                cell(&|row| match row.question_id() {
                    Some(id) => format!("{id}: {}", row.ask),
                    None => row.ask.clone(),
                }),
                cell(&|row| named(row, row.default_text(reg))),
                cell(&|row| named(row, &row.cost_of_default)),
            ));
        }
    }
    out.push('\n');
    out
}

/// The milestone after `exit`, whose questions the exit prints as "asked now"; `None` after M8.
#[must_use]
pub fn asked_at_exit(exit: Milestone) -> Option<Milestone> {
    Milestone::ALL.into_iter().find(|m| *m > exit)
}

/// True while `row` is past its deadline at milestone `at` without an answer. A default in force
/// and a silent row both count: neither lets a result claim more than the default does.
fn undecided_at(row: &OpenQuestionRow, at: Milestone) -> bool {
    matches!(row.status, OpenStatus::Open | OpenStatus::Defaulted)
        && matches!(row.deadline, Deadline::Milestone(d) if d <= at)
}

/// True for a part that holds a measured result.
fn has_result(part: &Part) -> bool {
    matches!(part.status, Status::Pass | Status::Fail | Status::NoClaim)
}

/// True if a part was measured on a device: its gate has only device tiers, or its scope or its
/// command names one.
fn rests_on_a_device(gate: &GateRow, part: &Part) -> bool {
    let names_device = |text: &str| {
        text.split(|c: char| !c.is_ascii_alphanumeric())
            .any(is_device_tier_token)
    };
    let device_only = gate.tier.iter().any(|t| is_device_tier_token(t))
        && !gate.tier.iter().any(|t| is_cpu_tier_token(t));
    device_only || part.scope.as_deref().is_some_and(names_device) || names_device(&part.command)
}

/// What a recorded result claims although the default of `row` removed it.
fn claims_what_the_default_removed(
    row: &OpenQuestionRow,
    gate: &GateRow,
    part: &Part,
) -> Option<String> {
    let passed = part.status == Status::Pass;
    let blocks_gate = row.blocks.contains(&gate.id);
    let written = format!(
        "{}\n{}\n{}",
        part.measured,
        part.detail.as_deref().unwrap_or(""),
        part.scope.as_deref().unwrap_or("")
    )
    .to_lowercase();

    match (row.id.as_str(), gate.claim) {
        ("OPEN-SPARK-1", Some(claim @ (Claim::Performance | Claim::Parity)))
            if passed && rests_on_a_device(gate, part) =>
        {
            return Some(format!(
                "rests a claim of kind `{}` on a device",
                claim.as_str()
            ));
        }
        ("OPEN-GAUNT-1", Some(Claim::Reality)) if passed => {
            return Some("claims Reality".to_owned());
        }
        ("OPEN-PROG-2", _) if written.contains("independently accepted") => {
            return Some("is worded \"independently accepted\"".to_owned());
        }
        _ => {}
    }
    if passed && blocks_gate && DEFAULT_LEAVES_GATES_UNRUN.contains(&row.id.as_str()) {
        return Some("passes a gate whose run the default rules out".to_owned());
    }

    let labelled = row.default_effect == DefaultEffect::LabelsResult
        && (blocks_gate || (row.id == "OPEN-SPARK-1" && rests_on_a_device(gate, part)));
    let label = row.result_label();
    let label = label.split(" (").next().unwrap_or(&label).to_lowercase();
    (labelled && !written.contains(&label) && !written.contains(&row.id.to_lowercase()))
        .then(|| format!("carries neither the label `{label}` nor the identifier of the question"))
}

/// Check (d), and the label of check (b): recorded results up to `exit` that claim what a default
/// has removed since its deadline.
#[must_use]
pub fn refused_claims(reg: &OpenRegister, gates: &Register, exit: Milestone) -> Vec<CheckBlock> {
    let mut blocks = Vec::new();
    for gate in &gates.gates {
        for part in gate.parts.iter().filter(|p| has_result(p)) {
            let Some(at) = Milestone::parse(&part.milestone).filter(|m| *m <= exit) else {
                continue;
            };
            for row in reg.rows.iter().filter(|r| undecided_at(r, at)) {
                if let Some(what) = claims_what_the_default_removed(row, gate, part) {
                    blocks.push(CheckBlock {
                        id: gate.id.clone(),
                        reason: format!(
                            "{}: the `{}` recorded at {at} {what}, while `{}` is undecided and its default holds: {}",
                            HarnessReason::OpenDefaultAddsClaim.as_str(),
                            part.status.as_str(),
                            row.id,
                            row.default
                        ),
                    });
                }
            }
        }
    }
    blocks
}

/// True if a gate has a record at `exit`: at least one of its latest due parts was run, and every
/// other one says why it was not. A gate whose strata all did not run has no record (`N41-15`).
fn has_record(gate: &GateRow, exit: Milestone) -> bool {
    let due = || {
        gate.parts
            .iter()
            .filter(|p| p.pilot_scope_id().is_none())
            .filter_map(|p| Some((Milestone::parse(&p.milestone)?, p)))
            .filter(|(m, _)| *m <= exit)
    };
    let Some(latest) = due().map(|(m, _)| m).max() else {
        return false;
    };
    let explained = |p: &Part| {
        !p.measured.trim().is_empty() || p.detail.as_deref().is_some_and(|d| !d.trim().is_empty())
    };
    let mut ran = false;
    for (_, part) in due().filter(|(m, _)| *m == latest) {
        if part.status != Status::NotRun {
            ran = true;
        } else if !explained(part) {
            return false;
        }
    }
    ran
}

/// Check (f): for every gate due at `exit` without a record, the defaulted questions that list it in
/// `blocks`. The gate query already blocks on the gate; this names the default behind it.
#[must_use]
pub fn defaults_behind_gates(
    reg: &OpenRegister,
    gates: &Register,
    exit: Milestone,
) -> Vec<CheckWarning> {
    let mut out = Vec::new();
    for gate in gates.due_gates(exit.as_str()) {
        if has_record(gate, exit) {
            continue;
        }
        for row in &reg.rows {
            if row.status == OpenStatus::Defaulted && row.blocks.contains(&gate.id) {
                out.push(CheckWarning {
                    id: row.id.clone(),
                    text: format!(
                        "{}: `{}` is due at {exit} and has no record, behind the default of `{}`: {}",
                        HarnessReason::OpenDefaultBlocksExit.as_str(),
                        gate.id,
                        row.id,
                        row.default
                    ),
                });
            }
        }
    }
    out
}

fn load_options() -> LoadOptions {
    LoadOptions {
        verify_records: true,
        verify_decision_beads: false,
        verify_lock: true,
        current_milestone: None,
        previous: None,
    }
}

/// The "capabilities removed" entries of the defaults in force at `exit`. A tree without a question
/// register has none.
pub fn capabilities_removed(
    root: &Path,
    exit: Milestone,
) -> Result<Vec<CapabilityRemovedEntry>, OpenLoadError> {
    if !root.join(OPEN_PATH).is_file() {
        return Ok(Vec::new());
    }
    let reg = open::load_register_with_options(root, &load_options())?;
    let report = open::due(root, &reg, exit)?;
    Ok(report
        .entries
        .into_iter()
        .filter(|entry| entry.reading == DueReading::Defaulted)
        .map(|entry| CapabilityRemovedEntry {
            fallback: reg
                .resolve(&entry.id)
                .map(|row| row.default.clone())
                .unwrap_or_default(),
            lost: entry.removed_capability.unwrap_or_default(),
            source: entry.id,
        })
        .collect())
}

fn due_lines(report: &DueReport) -> (Vec<String>, Vec<CheckBlock>) {
    let mut lines = vec![format!(
        "Due open questions at {}: {} total ({} answered, {} defaulted, {} silent).",
        report.exit,
        report.entries.len(),
        report.answered_count,
        report.defaulted_count,
        report.silent_count
    )];
    let mut blocks = Vec::new();
    for entry in &report.entries {
        let adr = entry.adr.as_deref().unwrap_or("no record named");
        lines.push(match entry.reading {
            DueReading::Answered => {
                format!("- `{}` (owner {}): answered ({adr})", entry.id, entry.owner)
            }
            DueReading::Defaulted => format!(
                "- `{}` (owner {}): defaulted ({adr}; removed capability: {})",
                entry.id,
                entry.owner,
                entry.removed_capability.as_deref().unwrap_or("none-stated")
            ),
            DueReading::Silent => {
                blocks.push(CheckBlock {
                    id: entry.id.clone(),
                    reason: format!(
                        "{}: due open question `{}` (deadline {}) has neither an answer nor a default ADR",
                        HarnessReason::OpenDecidedBySilence.as_str(),
                        entry.id,
                        entry.deadline
                    ),
                });
                format!(
                    "- `{}` (owner {}, deadline {}): SILENT — blocks exit",
                    entry.id, entry.owner, entry.deadline
                )
            }
        });
    }
    (lines, blocks)
}

/// Check (c): the questions of the next milestone, as the exit record prints them.
fn asked_now_lines(reg: &OpenRegister, exit: Milestone) -> Vec<String> {
    let Some(next) = asked_at_exit(exit) else {
        return vec![format!("Asked now: nothing; {exit} is the last milestone.")];
    };
    let mut lines = vec![format!("Asked now (owner input of {next}):")];
    for page in pages(reg, next) {
        if page.len() > 1 {
            lines.push(format!("- One page, {}:", page[0].page));
        }
        let indent = if page.len() > 1 { "  " } else { "" };
        for row in page {
            let status = row
                .question_id()
                .and_then(|id| reg.resolve(id))
                .map_or("asked", |q| q.status.as_str());
            lines.push(format!(
                "{indent}- `{}` [{status}]: {} Default: {}. It costs: {}",
                row.question(),
                row.ask,
                row.default_text(reg).trim_end_matches('.'),
                row.cost_of_default
            ));
        }
    }
    if lines.len() == 1 {
        lines.push("- nothing".to_owned());
    }
    lines
}

/// The exit check `owner-calendar` at `exit`, in the contract of the attached checks (`N40-05` §5a).
///
/// An error means that the check could not run at all, because the tree has no question register. A
/// register that does not load, or a missing gate register, is a finding and blocks the exit.
pub fn evaluate(root: &Path, exit: Milestone) -> Result<AttachedCheckPayload, OpenLoadError> {
    if !root.join(OPEN_PATH).is_file() {
        return Err(OpenLoadError::new(
            OPEN_PATH,
            None,
            1,
            HarnessReason::OpenRuleBroken,
            format!("no question register under `{}`", root.display()),
        ));
    }
    let payload = |section: String, blocks, warnings| AttachedCheckPayload {
        check: CHECK_ID.to_owned(),
        milestone: exit.as_str().to_owned(),
        section,
        blocks,
        warnings,
    };
    let unreadable = |what: &str, reason: String| {
        let block = CheckBlock {
            id: CHECK_ID.to_owned(),
            reason,
        };
        payload(format!("{what}: {}", block.reason), vec![block], Vec::new())
    };

    let loaded = open::load_register_with_options(root, &load_options())
        .and_then(|reg| open::due(root, &reg, exit).map(|report| (reg, report)));
    let (reg, report) = match loaded {
        Ok(both) => both,
        Err(e) => {
            return Ok(unreadable(
                "Failed to load open-question register",
                e.to_string(),
            ));
        }
    };

    let (mut lines, mut blocks) = due_lines(&report);
    let mut warnings = Vec::new();
    let gates = std::fs::read(root.join(GATES_PATH))
        .map_err(|e| format!("read {GATES_PATH}: {e}"))
        .and_then(|bytes| {
            parse_register_bytes(&bytes, GATES_PATH).map_err(|found| {
                found.first().map_or_else(
                    || format!("{GATES_PATH} does not parse"),
                    ToString::to_string,
                )
            })
        });
    match gates {
        Ok(gates) => {
            let refused = refused_claims(&reg, &gates, exit);
            for block in &refused {
                lines.push(format!("- `{}`: REFUSED: {}", block.id, block.reason));
            }
            blocks.extend(refused);
            warnings = defaults_behind_gates(&reg, &gates, exit);
        }
        Err(e) => {
            lines.push(format!(
                "Results were not checked against the defaults: {e}"
            ));
            blocks.push(CheckBlock {
                id: CHECK_ID.to_owned(),
                reason: format!("results cannot be checked against the defaults: {e}"),
            });
        }
    }
    for warning in &warnings {
        lines.push(format!("- `{}`: {}", warning.id, warning.text));
    }
    lines.extend(asked_now_lines(&reg, exit));
    Ok(payload(lines.join("\n"), blocks, warnings))
}

#[cfg(test)]
mod tests;
