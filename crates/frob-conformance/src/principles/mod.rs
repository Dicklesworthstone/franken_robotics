#![deny(unsafe_code)]

//! The twelve principles and the exit check `principles` (`N00-21`, step 6 of the exit runner).
//!
//! A principle that no test enforces is a slogan. [`register`] loads the principles with their
//! enforcers and derives the status of each one; [`check`] adds what only this crate can look up:
//! whether a due test, refusal or control exists. An enforcer that is not yet due is checked for its
//! form alone, except that a gate must be registered at once.

pub mod register;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use frob_core::registry::refusals::RefusalRegistry;

use crate::constructions::check_test_exists_in_tree;
use crate::exit::review::{AttachedCheckPayload, CheckBlock};
use register::{
    CONTROLS_PATH, Enforcer, Evidence, GATES_PATH, HISTORY_PATH, PRINCIPLES_PATH, PrincipleError,
    Status, Target, cell, milestone_number, parse_principles, status,
};

/// Identifier of the check in `scripts/exit/checks.toml`.
pub const CHECK_ID: &str = "principles";

const REFUSALS_PATH: &str = "registries/refusals.toml";

const USAGE: &str = "usage: principles check --exit <M0..M8> [--root <dir>] [--json]";

/// Look up one enforcer; the text says what is wrong with it.
fn finding(
    root: &Path,
    e: &Enforcer,
    evidence: &Evidence,
    refusals: &RefusalRegistry,
    exit: u8,
) -> Option<String> {
    let due = evidence.due_from(e).is_some_and(|m| m <= exit);
    if let Target::Gate(id) = &e.target {
        return match evidence.gate(id) {
            None => Some(format!("gate {id} is not in {GATES_PATH}")),
            Some((_, controls)) if due && controls.is_empty() => {
                Some(format!("gate {id} is due and has no negative control"))
            }
            Some(_) => None,
        };
    }
    if !due {
        return None;
    }
    let missing = match &e.target {
        Target::Test(path) => check_test_exists_in_tree(root, path).err(),
        Target::Refusal(code) => (!refusals.rows().iter().any(|r| r.code.as_str() == code))
            .then(|| format!("{code} is not in {REFUSALS_PATH}")),
        Target::Control(id) => evidence
            .control(id)
            .is_none()
            .then(|| format!("{id} is not in {CONTROLS_PATH}")),
        Target::Gate(_) | Target::Check(_) => None,
    };
    missing.or_else(|| {
        let id = e.control.as_ref()?;
        evidence
            .control(id)
            .is_none()
            .then(|| format!("`{}` names {id}, which is not in {CONTROLS_PATH}", e.target))
    })
}

/// What the exit record says about one enforcer.
fn describe(e: &Enforcer, wrong: Option<&str>, evidence: &Evidence, exit: u8) -> String {
    let state = match (wrong, evidence.due_from(e)) {
        (Some(reason), _) => reason.to_owned(),
        (None, None) => "not registered".to_owned(),
        (None, Some(m)) if m > exit => format!("from M{m}"),
        (None, Some(m)) => {
            let caught = evidence
                .last_caught(e)
                .map_or_else(|| "never".to_owned(), ToString::to_string);
            format!("due since M{m}, last caught: {caught}")
        }
    };
    format!("`{}` ({state})", e.target)
}

/// Run the check for the exit of `exit` on the tree at `root`.
///
/// An error means that a register did not load: the runner records the check as not run.
pub fn check(root: &Path, exit: u8) -> Result<AttachedCheckPayload, PrincipleError> {
    let read = |rel: &str| fs::read(root.join(rel)).map_err(|e| PrincipleError::new(rel, e));
    let principles = parse_principles(&read(PRINCIPLES_PATH)?)?;
    let refusals = RefusalRegistry::from_bytes(&read(REFUSALS_PATH)?)
        .map_err(|e| PrincipleError::new(REFUSALS_PATH, e))?;
    // The history file is made by the first recording session.
    let history = if root.join(HISTORY_PATH).exists() {
        read(HISTORY_PATH)?
    } else {
        Vec::new()
    };
    let evidence = Evidence::from_bytes(&read(GATES_PATH)?, &read(CONTROLS_PATH)?, &history)?;

    let mut blocks = Vec::new();
    let mut table = "| # | Principle | Status | Checks |\n|---|---|---|---|\n".to_owned();
    let mut counts = [0_usize; 3];
    for p in &principles {
        let state = status(p, &evidence, exit);
        counts[match state {
            Status::Enforced { .. } => 0,
            Status::NotYet { .. } => 1,
            Status::Unproven { .. } => 2,
        }] += 1;
        let block = |reason: String| CheckBlock {
            id: format!("principle-{}", p.n),
            reason,
        };
        let mut checks = Vec::with_capacity(p.enforcers.len());
        for e in &p.enforcers {
            let wrong = finding(root, e, &evidence, &refusals, exit);
            checks.push(describe(e, wrong.as_deref(), &evidence, exit));
            blocks.extend(wrong.map(block));
        }
        blocks.extend(state.block(exit).map(block));
        table.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            p.n,
            cell(&p.title),
            cell(&state.to_string()),
            cell(&checks.join("<br>"))
        ));
    }
    let [enforced, not_yet, unproven] = counts;
    Ok(AttachedCheckPayload {
        check: CHECK_ID.to_owned(),
        milestone: format!("M{exit}"),
        section: format!(
            "Principles at the exit of M{exit}: {enforced} enforced, {not_yet} not yet, {unproven} unproven.\n\n{table}"
        ),
        blocks,
        warnings: Vec::new(),
    })
}

struct Args {
    exit: u8,
    root: PathBuf,
    json: bool,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut it = args.iter().map(String::as_str);
    if it.next() != Some("check") {
        return Err("the only subcommand is `check`".to_owned());
    }
    let (mut exit, mut root, mut json) = (None, None, false);
    while let Some(arg) = it.next() {
        match arg {
            "--json" => json = true,
            "--exit" => {
                let raw = it.next().unwrap_or("");
                exit = Some(
                    milestone_number(raw)
                        .ok_or_else(|| format!("expected a milestone M0..M8, got `{raw}`"))?,
                );
            }
            "--root" => root = Some(PathBuf::from(it.next().ok_or("`--root` has no value")?)),
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    let default_root = || {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        here.ancestors().nth(2).unwrap_or(here).to_path_buf()
    };
    Ok(Args {
        exit: exit.ok_or("`--exit <M0..M8>` is missing")?,
        root: root.unwrap_or_else(default_root),
        json,
    })
}

/// The example `principles`. Exit code 0 whenever the check ran, whatever it found.
pub fn run_cli<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let args = parse_args(args).map_err(|e| {
        let _ = writeln!(stderr, "principles: {e}\n{USAGE}");
        2_u8
    })?;
    let mut failed = |e: &dyn std::fmt::Display| {
        let _ = writeln!(stderr, "principles: {e}");
        1_u8
    };
    let payload = check(&args.root, args.exit).map_err(|e| failed(&e))?;
    let text = if args.json {
        payload.to_canonical_json().map_err(|e| failed(&e))?
    } else {
        let blocks = payload.blocks.iter();
        let blocks: String = blocks
            .map(|b| format!("\nblocks: {}: {}", b.id, b.reason))
            .collect();
        format!("{}{blocks}", payload.section.trim_end())
    };
    writeln!(stdout, "{text}").map_err(|e| failed(&e))
}
