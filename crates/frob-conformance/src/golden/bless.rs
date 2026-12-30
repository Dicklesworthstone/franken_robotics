//! Who may fill in an identity, and from what (`NJL-07`).
//!
//! An identity comes from a passing end-to-end log of a clean commit, and the session that takes it
//! over is not one that implemented the crate which computes it. The log carries it as a passed
//! `digest` assertion named `identity:<abbreviation>`.

use std::fs;
use std::path::Path;

use super::{Blessed, BlessingRecord, GoldenError, IDENTITIES, Tree, sha256_hex, write_text};
use crate::e2e::json::{self, JsonValue};
use crate::e2e::lint::lint_log_file;
use crate::register::validate::is_session_implementer;

/// Prefix of the assertions that carry an identity.
pub const ASSERTION: &str = "identity:";

/// What `bless` is asked to do.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub artifact: &'a str,
    pub log: &'a Path,
    /// The session that confirms the identities.
    pub reviewed_by: &'a str,
    /// The sessions that wrote the crate computing them, separated by commas.
    pub implemented_by: &'a str,
}

/// Whether two comma-separated lists of sessions have a member in common.
pub(super) fn shares_session(sessions: &str, implemented_by: &str) -> bool {
    sessions
        .split(',')
        .any(|s| is_session_implementer(s, implemented_by))
}

fn has_session(sessions: &str) -> bool {
    sessions
        .split(',')
        .all(|s| !s.trim().trim_start_matches("session:").is_empty())
}

struct Log {
    commit: String,
    sha256: String,
    /// Abbreviation and full identity, in the order of the log.
    identities: Vec<(String, String)>,
}

/// Read a log and refuse one that does not show a full run on a clean commit that passed.
fn read_log(path: &Path) -> Result<Log, GoldenError> {
    let shown = path.display();
    let invalid = |e: String| GoldenError::new("bless-log-invalid", format!("{shown}: {e}"));
    let findings = lint_log_file(path, &[], None).map_err(invalid)?;
    if let Some(first) = findings.first() {
        return Err(invalid(format!(
            "{} findings of the log lint, first {first:?}",
            findings.len()
        )));
    }
    let bytes = fs::read(path).map_err(|e| invalid(e.to_string()))?;
    let text = std::str::from_utf8(&bytes).map_err(|e| invalid(e.to_string()))?;
    let events: Vec<JsonValue> = text
        .lines()
        .map(json::parse_strict)
        .collect::<Result<_, _>>()
        .map_err(|e| invalid(e.to_string()))?;
    let field = |event: &JsonValue, name: &str| {
        let found = event.get(name).and_then(JsonValue::as_str);
        found.unwrap_or_default().to_owned()
    };
    let of_kind = |kind: &str| {
        events
            .iter()
            .filter(|e| field(e, "event") == kind)
            .collect::<Vec<_>>()
    };

    // The first `start` is that of the run; the others open its steps.
    let starts = of_kind("start");
    let start = starts
        .first()
        .ok_or_else(|| invalid("no start".to_owned()))?;
    let commit = field(start, "commit");
    if start.get("dirty").and_then(JsonValue::as_bool) != Some(false) {
        let message =
            format!("{shown}: the run was made on {commit} with changes that no commit holds");
        return Err(GoldenError::new("bless-dirty-commit", message));
    }
    if field(start, "scale") != "full" {
        let message = format!("{shown}: scale is `{}`", field(start, "scale"));
        return Err(GoldenError::new("bless-small-mode", message));
    }
    // `frob-e2e` writes a private value as `<private:HASH>` and keeps no copy of private output.
    let withheld = |e: &&JsonValue| e.get("stdout_path").and_then(JsonValue::as_str) == Some("");
    if text.contains("<private") || of_kind("cmd").iter().any(withheld) {
        let message = format!("{shown}: the run read a private scene");
        return Err(GoldenError::new("bless-private-log", message));
    }
    let [summary] = of_kind("summary")[..] else {
        return Err(invalid("not one summary".to_owned()));
    };
    let exit = summary.get("exit").and_then(JsonValue::as_i64);
    let failed = summary.get("asserts_failed").and_then(JsonValue::as_i64);
    let plant = field(start, "plant");
    if (exit, failed) != (Some(0), Some(0)) || !plant.is_empty() {
        let message =
            format!("{shown}: exit {exit:?}, {failed:?} failed assertions, plant `{plant}`");
        return Err(GoldenError::new("bless-failed-log", message));
    }

    let identities = of_kind("assert")
        .into_iter()
        .filter(|e| field(e, "kind") == "digest" && field(e, "status") == "pass")
        .filter_map(|e| {
            let name = field(e, "name");
            let abbrev = name.strip_prefix(ASSERTION)?.to_owned();
            Some((abbrev, field(e, "observed")))
        })
        .collect();
    Ok(Log {
        commit,
        sha256: sha256_hex(&bytes),
        identities,
    })
}

/// Copy the identities that an artifact defines from a log into the map, with a record of who did it.
/// The map on disk changes only if every identity of the log is accepted.
pub fn bless(
    tree: &mut Tree,
    dir: &Path,
    request: Request<'_>,
) -> Result<BlessingRecord, GoldenError> {
    let Request {
        artifact,
        reviewed_by,
        implemented_by,
        ..
    } = request;
    if !has_session(reviewed_by) || !has_session(implemented_by) {
        let message = "name the reviewing session and the sessions that wrote the owner crate";
        return Err(GoldenError::new("bless-session-unknown", message));
    }
    if shares_session(reviewed_by, implemented_by) {
        let message = format!("{reviewed_by} is among those who implemented it ({implemented_by})");
        return Err(GoldenError::new("bless-self", message));
    }
    let log = read_log(request.log)?;

    let blessed = Blessed {
        by: reviewed_by.to_owned(),
        commit: log.commit.clone(),
        log: log.sha256.clone(),
    };
    let mut map = tree.identities.clone();
    let mut record = BlessingRecord {
        artifact: artifact.to_owned(),
        by: reviewed_by.to_owned(),
        implemented_by: implemented_by.to_owned(),
        commit: log.commit,
        log: log.sha256,
        set: Vec::new(),
        replaced: Vec::new(),
    };
    for (abbrev, full) in log.identities {
        let Some(row) = map.rows.iter_mut().find(|r| r.abbrev == abbrev) else {
            let message = format!("`{abbrev}` is not in the identity map");
            return Err(GoldenError::new("abbreviation-unknown", message));
        };
        if row.defined_by != artifact {
            let message = format!(
                "`{abbrev}` is defined by {}, not by {artifact}",
                row.defined_by
            );
            return Err(GoldenError::new("bless-not-defined-here", message));
        }
        if !row.admits(&full) {
            let message = format!("`{abbrev}` cannot stand for `{full}`");
            return Err(GoldenError::new("identity-map-invalid", message));
        }
        if record.set.contains(&abbrev) {
            if row.full == full {
                continue;
            }
            let message = format!("the log gives `{abbrev}` as `{}` and `{full}`", row.full);
            return Err(GoldenError::new("identity-second-value", message));
        }
        if !row.full.is_empty() && row.full != full {
            record.replaced.push(format!("{abbrev} = {}", row.full));
        }
        row.full = full;
        row.blessed = blessed.clone();
        record.set.push(abbrev);
    }
    if record.set.is_empty() {
        let message = format!("no passed digest assertion named `{ASSERTION}<abbreviation>`");
        return Err(GoldenError::new("bless-no-identity", message));
    }
    map.blessings.push(record.clone());
    map.check_rows()?;
    write_text(dir, IDENTITIES, &map.render())?;
    tree.identities = map;
    Ok(record)
}
