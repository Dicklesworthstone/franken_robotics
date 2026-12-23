//! Content-addressed `ClaimId`s for the rows of `registries/gates.toml` (`RC2-08`).
//!
//! `record_gate` accepts a `pass` only for a gate whose `claim_id` is a real `ClaimId`
//! (`clm:` and 64 hex digits). This module derives that id from the row itself, so that
//! nobody types a hash by hand and a threshold edit changes the id:
//!
//! - claim kind: the row's `claim`;
//! - subjects: the gate id, plus the invariant that defines it, where one is named in
//!   [`DEFINING_RULES`];
//! - statement: the registered `threshold` text, exactly;
//! - scope: the row's tiers as the validity region (`unassigned` declares none).
//!
//! The same function serves the generator (the `gate_claim_ids` example), the
//! `cargo xtask check-generated` row `gate-claim-ids`, `parity::hygiene_id` and the
//! rule-to-gate map. It depends strictly on `std` and `frob-core`, because `xtask`
//! compiles this file through `#[path]` without linking `frob-conformance`.
#![deny(unsafe_code)]

use frob_core::evidence::{Scope, ScopeDomain};
use frob_core::graph_id::{ClaimId, parse_claim_kind};
use frob_core::registry::toml::{self, Table, Value};

/// Repository-relative path of the gate register.
pub const GATES_PATH: &str = "registries/gates.toml";

/// Milestones whose rows, other than kill rows, must carry a derived `ClaimId`.
///
/// A later milestone joins this list when its thresholds are frozen, because every
/// threshold edit changes the id.
pub const REQUIRED_MILESTONES: &[&str] = &["M0", "M1"];

/// Gates whose claim names a defining invariant besides the gate itself.
///
/// The rule-to-gate map resolves these invariants through the same table as the
/// claim preimage, including the two admissions for sealed Lean capsules.
pub const DEFINING_RULES: &[(&str, &str)] = &[
    ("GATE-GAUNT-01", "INV-GAUNT-02"),
    ("GATE-GAUNT-05", "INV-GAUNT-01"),
    ("GATE-GAUNT-10", "INV-GAUNT-06"),
    ("INT-ASUP-01", "INV-SUITE-02"),
    ("INT-CUDA-01", "INV-SUITE-03"),
    ("INT-FLN-01", "INV-LEMMA-06"),
    ("INT-FLN-02", "INV-LEMMA-06"),
    ("INT-FMCP-01", "INV-SUITE-02"),
    ("INT-FNP-01", "INV-SUITE-03"),
    ("INT-FNP-02", "INV-SUITE-03"),
    ("INT-FSIM-01", "INV-SUITE-03"),
    ("INT-FSIM-02", "INV-SUITE-03"),
    ("INT-FSIM-03", "INV-SUITE-03"),
    ("INT-FSIM-04", "INV-SUITE-03"),
    ("INT-FSIM-05", "INV-SUITE-03"),
    ("INT-FSIM-06", "INV-SUITE-03"),
    ("INT-FSIM-07", "INV-SUITE-03"),
    ("INT-FSIM-08", "INV-SUITE-03"),
    ("INT-FSIM-09", "INV-SUITE-03"),
    ("INT-FSIM-10", "INV-SUITE-03"),
    ("INT-FSIM-11", "INV-SUITE-01"),
    ("INT-FSIM-16", "INV-SUITE-03"),
    ("INT-FSIM-18", "INV-SUITE-05"),
    ("INT-FSQL-01", "INV-SUITE-03"),
    ("INT-FSQL-02", "INV-SUITE-03"),
    ("INT-FSYM-01", "INV-SUITE-03"),
    ("INT-FSYM-02", "INV-SUITE-03"),
    ("INT-FT-01", "INV-SUITE-03"),
    ("INT-FT-02", "INV-SUITE-03"),
    ("INT-TOOLCHAIN-01", "INV-SUITE-03"),
];

/// The tier word that declares no validity region yet.
const UNASSIGNED_TIER: &str = "unassigned";

/// The invariant that defines `gate_id`, when [`DEFINING_RULES`] names one.
#[must_use]
pub fn defining_rule(gate_id: &str) -> Option<&'static str> {
    DEFINING_RULES
        .iter()
        .find(|(gate, _)| *gate == gate_id)
        .map(|&(_, rule)| rule)
}

/// The validity region a row's tiers declare: the sorted assigned tiers, joined by `,`.
#[must_use]
pub fn scope_for_tiers<S: AsRef<str>>(tiers: &[S]) -> Scope {
    let mut named: Vec<&str> = tiers
        .iter()
        .map(|t| t.as_ref().trim())
        .filter(|t| !t.is_empty() && *t != UNASSIGNED_TIER)
        .collect();
    named.sort_unstable();
    named.dedup();
    let validity_region = if named.is_empty() {
        ScopeDomain::Unrestricted
    } else {
        ScopeDomain::Named(named.join(","))
    };
    Scope {
        validity_region,
        ..Scope::default()
    }
}

/// Derive the `ClaimId` text (`clm:<64 hex>`) of one gate row.
///
/// # Errors
///
/// Returns the reason when `claim` is not one of the seven claim kinds or the threshold
/// is empty.
pub fn derive<S: AsRef<str>>(
    gate_id: &str,
    claim: &str,
    threshold: &str,
    tiers: &[S],
) -> Result<String, String> {
    let kind = parse_claim_kind(claim.trim()).map_err(|e| e.to_string())?;
    let mut subjects = vec![gate_id];
    subjects.extend(defining_rule(gate_id));
    ClaimId::compute(kind, subjects, threshold, scope_for_tiers(tiers))
        .map(|id| id.to_string())
        .map_err(|e| e.to_string())
}

/// The fields of one `[[gate]]` row that the derivation reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateClaimRow {
    pub id: String,
    pub kind: String,
    pub claim: String,
    pub claim_id: String,
    /// 1-based line of the `claim_id` value, when the row has one.
    pub claim_id_line: Option<u32>,
    pub threshold: String,
    pub milestone: String,
    pub tiers: Vec<String>,
}

impl GateClaimRow {
    /// Kill rows carry no claim by design.
    #[must_use]
    pub fn is_kill(&self) -> bool {
        self.kind == "kill" || (self.kind.is_empty() && self.id.starts_with("KILL-"))
    }

    /// A row must hold the derived id when it is not a kill row and either its milestone
    /// is in [`REQUIRED_MILESTONES`] or it already holds a `ClaimId` (which must not go
    /// stale).
    #[must_use]
    pub fn in_scope(&self) -> bool {
        !self.is_kill()
            && (REQUIRED_MILESTONES.contains(&self.milestone.as_str())
                || self.claim_id.starts_with(ClaimId::PREFIX))
    }

    /// The id this row must carry.
    ///
    /// # Errors
    ///
    /// Returns the reason the row cannot be derived.
    pub fn expected(&self) -> Result<String, String> {
        derive(
            &self.id,
            &self.claim,
            &self.threshold,
            self.tiers.as_slice(),
        )
    }
}

fn str_field(table: &Table, key: &str) -> String {
    table
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Read the rows of a gate register.
///
/// # Errors
///
/// Returns the parse error, or a message when a `gate` entry is not a table.
pub fn read_rows(bytes: &[u8]) -> Result<Vec<GateClaimRow>, String> {
    let doc = toml::parse(bytes).map_err(|e| e.with_path(GATES_PATH))?;
    let Some(gates) = doc.get("gate") else {
        return Ok(Vec::new());
    };
    let Some(gates) = gates.as_array() else {
        return Err(format!("{GATES_PATH}: `gate` is not an array of tables"));
    };
    gates
        .iter()
        .map(|entry| {
            let Value::Table(table) = &entry.value else {
                return Err(format!(
                    "{GATES_PATH}:{}: a `gate` entry is not a table",
                    entry.line
                ));
            };
            let tiers = table
                .get("tier")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|t| t.value.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            Ok(GateClaimRow {
                id: str_field(table, "id"),
                kind: str_field(table, "kind"),
                claim: str_field(table, "claim"),
                claim_id: str_field(table, "claim_id"),
                claim_id_line: table.get_spanned("claim_id").map(|s| s.line),
                threshold: str_field(table, "threshold"),
                milestone: str_field(table, "milestone"),
                tiers,
            })
        })
        .collect()
}

/// A row whose stored `claim_id` is not the derived one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mismatch {
    pub gate: String,
    pub stored: String,
    /// The derived id, or the reason none can be derived.
    pub expected: Result<String, String>,
}

impl Mismatch {
    /// One line naming the row, what it holds and what it must hold.
    #[must_use]
    pub fn describe(&self) -> String {
        match &self.expected {
            Ok(id) => format!(
                "{}: claim_id is `{}`, derived `{id}`",
                self.gate, self.stored
            ),
            Err(reason) => format!("{}: no ClaimId can be derived: {reason}", self.gate),
        }
    }
}

/// Every in-scope row whose `claim_id` differs from its derivation, in file order.
#[must_use]
pub fn mismatches(rows: &[GateClaimRow]) -> Vec<Mismatch> {
    rows.iter()
        .filter(|row| row.in_scope())
        .filter_map(|row| {
            let expected = row.expected();
            (expected.as_deref() != Ok(row.claim_id.as_str())).then(|| Mismatch {
                gate: row.id.clone(),
                stored: row.claim_id.clone(),
                expected,
            })
        })
        .collect()
}

/// Check a gate register's bytes.
///
/// # Errors
///
/// Returns the parse error when the bytes are not a readable register.
pub fn check(bytes: &[u8]) -> Result<Vec<Mismatch>, String> {
    read_rows(bytes).map(|rows| mismatches(&rows))
}

/// Rewrite the `claim_id` line of every mismatched row and change nothing else.
///
/// Returns the new text and the ids of the rows it changed.
///
/// # Errors
///
/// Returns a message when a row cannot be derived, has no `claim_id` line, or its line
/// does not hold the key alone; nothing is rewritten then.
pub fn rewrite(text: &str) -> Result<(String, Vec<String>), String> {
    let rows = read_rows(text.as_bytes())?;
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_owned).collect();
    let mut changed = Vec::new();
    for found in mismatches(&rows) {
        let id = found
            .expected
            .clone()
            .map_err(|_| format!("{GATES_PATH}: {}", found.describe()))?;
        let Some(line_no) = rows
            .iter()
            .find(|r| r.id == found.gate)
            .and_then(|r| r.claim_id_line)
        else {
            return Err(format!(
                "{GATES_PATH}: {} has no claim_id line to rewrite",
                found.gate
            ));
        };
        let index = usize::try_from(line_no)
            .ok()
            .and_then(|n| n.checked_sub(1))
            .filter(|&i| i < lines.len())
            .ok_or_else(|| format!("{GATES_PATH}: line {line_no} is outside the file"))?;
        let line = &lines[index];
        if !line.trim_start().starts_with("claim_id") {
            return Err(format!(
                "{GATES_PATH}:{line_no}: {}'s claim_id shares its line with other text",
                found.gate
            ));
        }
        let ending = if line.ends_with("\r\n") {
            "\r\n"
        } else if line.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        lines[index] = format!("claim_id = \"{id}\"{ending}");
        changed.push(found.gate);
    }
    let rewritten: String = lines.concat();
    let left = check(rewritten.as_bytes())?;
    if let Some(first) = left.first() {
        return Err(format!(
            "{GATES_PATH}: after rewriting, {} rows still differ; first: {}",
            left.len(),
            first.describe()
        ));
    }
    Ok((rewritten, changed))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAUNT05_THRESHOLD: &str = "Oracle hygiene: every fixture has a pin, a date and a capture script; a planted fixture regenerated from the candidate fails CI; no foreign tool appears in any production dependency graph; a planted G2 result offered as Reality is refused";
    const GAUNT05_ID: &str = "clm:81dfb372d76e755f7fd36ac4af1cbdddfe1b14a9725627beafb15a28069dcca9";

    fn row(id: &str, milestone: &str, claim_id: &str) -> String {
        format!(
            "\n[[gate]]\nid = \"{id}\"\nkind = \"convergence\"\nclaim = \"known-answer\"\nclaim_id = \"{claim_id}\"\nsection = \"38.15\"\nthreshold = \"threshold of {id}\"\nmilestone = \"{milestone}\"\ntier = [\"G0:host\"]\ncontrols = []\n\n[[gate.part]]\nmilestone = \"{milestone}\"\nstatus = \"not-run\"\nmeasured = \"\"\nevidence = []\nrecorded = {{ date = \"\", session = \"\", implemented_by = \"\" }}\n"
        )
    }

    fn register(rows: &[String]) -> String {
        format!(
            "# Header comment that must survive.\n\nschema = \"frob.gates/1\"\n{}",
            rows.concat()
        )
    }

    #[test]
    fn reproduces_the_recorded_gaunt_05_id() {
        let id = derive(
            "GATE-GAUNT-05",
            "known-answer",
            GAUNT05_THRESHOLD,
            &["G2:host"],
        );
        assert_eq!(id.as_deref(), Ok(GAUNT05_ID));
    }

    #[test]
    fn changes_with_threshold_kind_and_scope() {
        let base = derive("GATE-X-01", "known-answer", "rho <= 0.95", &["G0:host"]).unwrap();
        let threshold = derive("GATE-X-01", "known-answer", "rho <= 0.96", &["G0:host"]).unwrap();
        let kind = derive("GATE-X-01", "performance", "rho <= 0.95", &["G0:host"]).unwrap();
        let scope = derive("GATE-X-01", "known-answer", "rho <= 0.95", &["G1:host"]).unwrap();
        let unassigned =
            derive("GATE-X-01", "known-answer", "rho <= 0.95", &["unassigned"]).unwrap();
        let subject = derive("GATE-X-02", "known-answer", "rho <= 0.95", &["G0:host"]).unwrap();
        let all = [&base, &threshold, &kind, &scope, &unassigned, &subject];
        for (i, a) in all.iter().enumerate() {
            assert!(ClaimId::parse(a).is_ok(), "{a} parses");
            for b in &all[i + 1..] {
                assert_ne!(a, b);
            }
        }
        // Tier order and repetition do not matter.
        assert_eq!(
            derive("GATE-X-01", "known-answer", "t", &["G2:host", "G0:host"]),
            derive(
                "GATE-X-01",
                "known-answer",
                "t",
                &["G0:host", "G2:host", "G0:host"]
            )
        );
    }

    #[test]
    fn refuses_unknown_kind_and_empty_threshold() {
        assert!(derive("GATE-X-01", "vibes", "t", &["G0:host"]).is_err());
        assert!(derive("GATE-X-01", "known-answer", "", &["G0:host"]).is_err());
    }

    #[test]
    fn defining_rules_are_subjects() {
        let with_rule = derive("GATE-GAUNT-01", "known-answer", "t", &["G0:host"]).unwrap();
        let expected = ClaimId::compute(
            frob_core::evidence::ClaimKind::KnownAnswer,
            ["GATE-GAUNT-01", "INV-GAUNT-02"],
            "t",
            scope_for_tiers(&["G0:host"]),
        )
        .unwrap()
        .to_string();
        assert_eq!(with_rule, expected);
        assert_eq!(defining_rule("GATE-GAUNT-10"), Some("INV-GAUNT-06"));
        assert_eq!(defining_rule("INT-ASUP-01"), Some("INV-SUITE-02"));
        assert_eq!(defining_rule("INT-FSIM-18"), Some("INV-SUITE-05"));
        assert_eq!(defining_rule("GATE-MARROW-01"), None);
    }

    #[test]
    fn check_names_self_named_rows_and_leaves_kill_and_later_rows() {
        let kill = "\n[[gate]]\nid = \"KILL-X-01\"\nkind = \"kill\"\nsection = \"1\"\ntrigger = \"t\"\nfallback = \"f\"\n";
        let text = register(&[
            row("GATE-A-01", "M0", "GATE-A-01"),
            row("GATE-B-01", "M1", "GATE-B-01"),
            row("GATE-C-01", "M2", "GATE-C-01"),
            kill.to_owned(),
        ]);
        let found = check(text.as_bytes()).unwrap();
        let gates: Vec<&str> = found.iter().map(|m| m.gate.as_str()).collect();
        assert_eq!(gates, ["GATE-A-01", "GATE-B-01"]);
        assert!(
            found[0]
                .describe()
                .contains("GATE-A-01: claim_id is `GATE-A-01`")
        );
    }

    #[test]
    fn rewrite_changes_only_claim_id_lines_and_then_checks_clean() {
        let text = register(&[
            row("GATE-A-01", "M0", "GATE-A-01"),
            row("GATE-C-01", "M2", "GATE-C-01"),
        ]);
        let (out, changed) = rewrite(&text).unwrap();
        assert_eq!(changed, ["GATE-A-01"]);
        assert!(check(out.as_bytes()).unwrap().is_empty());
        let before: Vec<&str> = text.lines().collect();
        let after: Vec<&str> = out.lines().collect();
        assert_eq!(before.len(), after.len());
        let differing: Vec<(&str, &str)> = before
            .iter()
            .zip(&after)
            .filter(|(a, b)| a != b)
            .map(|(a, b)| (*a, *b))
            .collect();
        assert_eq!(differing.len(), 1);
        assert_eq!(differing[0].0, "claim_id = \"GATE-A-01\"");
        assert!(differing[0].1.starts_with("claim_id = \"clm:"));
        assert!(out.starts_with("# Header comment that must survive.\n"));
        // A second rewrite changes nothing.
        let (again, changed_again) = rewrite(&out).unwrap();
        assert_eq!(again, out);
        assert!(changed_again.is_empty());
    }

    #[test]
    fn stale_derived_id_is_named_after_a_threshold_edit() {
        let (out, _) = rewrite(&register(&[row("GATE-A-01", "M0", "GATE-A-01")])).unwrap();
        let edited = out.replace("threshold of GATE-A-01", "threshold of GATE-A-01, edited");
        let found = check(edited.as_bytes()).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].gate, "GATE-A-01");
        assert!(found[0].stored.starts_with("clm:"));
    }

    #[test]
    fn a_later_row_holding_a_claim_id_is_checked() {
        let text = register(&[row(
            "GATE-C-01",
            "M3",
            "clm:0000000000000000000000000000000000000000000000000000000000000000",
        )]);
        let found = check(text.as_bytes()).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].gate, "GATE-C-01");
    }
}
