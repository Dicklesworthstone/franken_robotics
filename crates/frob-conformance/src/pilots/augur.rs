//! BD-043 (GATE-GAUNT-08): the Augur plan-time pilots re-run from the reproduction archive.
//!
//! The pilots' drivers are Python programs inside `planning/astra-10x-reproduction.zip`;
//! `tools/pilots/augur_rerun.py` runs them on an extracted revision and reports their
//! observed values, and `pilots append-result` records those values in the plan-time
//! ledger, which derives `reproduced` or `differs`. This module holds what the Rust side
//! decides about that re-run:
//!
//! - [`AUGUR_ROWS`]: the ten rows (nine groups) of BD-043's table and their ledger records;
//! - the sill comparison: the driver's 156 (static verdict, dynamic outcome) pairs, the four
//!   counts derived from them, and the plant `BD-043:cx-283` (feature `cx-283`), which takes
//!   a static rejection as final;
//! - [`zero_cost_ceiling`]: the pusher ceiling recomputed from a run's own medians;
//! - [`license_sill_entries`]: the step by which a `reproduced` sill result licenses the
//!   catalogue entries CX-195, CX-263 and CX-283 (`rerun = true` with the result's receipt).
//!
//! No value here is a measurement of the product: the pilots' laws are artificial, their
//! loads stipulated and their plants scalar or planar.

use std::fmt;

use frob_core::json::{Json, Limits as JsonLimits, admit};

use crate::pilots::funding::RerunStatus;
use crate::pilots::plan_time::{ExactRat, observed_matches_expected, parse_exact_rat};
use crate::pilots::schema::ExpectedValue;

/// The bead that owns the re-run of every record in [`AUGUR_ROWS`].
pub const AUGUR_RERUN_BEAD: &str = "BD-043";

/// The ledger record of the sill row, whose receipt licenses three catalogue entries.
pub const SILL_RECORD: &str = "PILOT-PT-16";

/// One row of BD-043's table: where its drivers are, how they run, how values compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AugurRow {
    /// Review group; the pusher and its audit are one group with two records.
    pub group: &'static str,
    /// Plan-time ledger record that receives this row's results.
    pub record: &'static str,
    /// Path of the row's material inside the archive.
    pub archive_path: &'static str,
    /// Driver commands, run from the directory of `archive_path`.
    pub commands: &'static [&'static str],
    /// Comparison kinds of the row's expected values.
    pub comparison: &'static str,
}

/// BD-043's table: ten rows in nine groups.
pub const AUGUR_ROWS: [AugurRow; 10] = [
    AugurRow {
        group: "Material probe",
        record: "PILOT-PT-03",
        archive_path: "mor/repro/P02-identification.py",
        commands: &["python3 -B P02-identification.py"],
        comparison: "exact",
    },
    AugurRow {
        group: "Pad family",
        record: "PILOT-PT-04",
        archive_path: "mor/repro/P02-identification-family.py",
        commands: &[
            "python3 -B P02-identification-family.py",
            "python3 -B AUD01-recheck.py",
        ],
        comparison: "exact, printed-digits",
    },
    AugurRow {
        group: "Sensor aliasing",
        record: "PILOT-PT-05",
        archive_path: "mor/repro/P03-sensor.py",
        commands: &["python3 -B P03-sensor.py", "python3 -B AUD01-recheck.py"],
        comparison: "exact rationals",
    },
    AugurRow {
        group: "Pusher",
        record: "PILOT-PT-08",
        archive_path: "pusher/pilot.py",
        commands: &[
            "python3 -B pilot.py --arm specialized",
            "python3 -B pilot.py --arm composed",
            "python3 -B pilot.py",
            "python3 -B check_locked_pusher_z3.py",
        ],
        comparison: "exact, band",
    },
    AugurRow {
        group: "Pusher",
        record: "PILOT-PT-09",
        archive_path: "pusher/audit_pilot/timing_ceiling.py",
        commands: &[
            "python3 -B timing_ceiling.py",
            "python3 -B z3_qe_produce.py",
        ],
        comparison: "printed-digits, exact",
    },
    AugurRow {
        group: "Labels and deadlines",
        record: "PILOT-PT-10",
        archive_path: "information/deadline_check.py",
        commands: &["python3 -B deadline_check.py", "z3 compare_cod3_tags.smt2"],
        comparison: "exact rationals, exact",
    },
    AugurRow {
        group: "Decision reuse",
        record: "PILOT-PT-11",
        archive_path: "information/reuse_check.py",
        commands: &["python3 -B reuse_check.py"],
        comparison: "exact",
    },
    AugurRow {
        group: "Shared bus",
        record: "PILOT-PT-12",
        archive_path: "information/contract_bus_check.py",
        commands: &["python3 -B contract_bus_check.py"],
        comparison: "exact",
    },
    AugurRow {
        group: "Admission fixtures",
        record: "PILOT-PT-S3",
        archive_path: "followups/r2_contracts.py",
        commands: &["python3 -B r2_contracts.py", "python3 -B r4_contracts.py"],
        comparison: "exact",
    },
    AugurRow {
        group: "Sill",
        record: SILL_RECORD,
        archive_path: "sill/planar_sill_pilot.py",
        commands: &[
            "python3 -B planar_sill_pilot.py --quick --tag quick --out <scratch>/planar_quick.json",
            "python3 -B quasistatic_sill.py",
        ],
        comparison: "exact",
    },
];

// ============================================================================
// Sill comparison
// ============================================================================

/// One sill case: the static screen's verdict and the planar dynamic outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SillPair {
    /// The quasi-static screen admits the case.
    pub static_pass: bool,
    /// The planar dynamic scorer labels the case a success.
    pub dynamic_success: bool,
}

/// Counts derived from the sill pairs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SillCounts {
    pub total: u64,
    pub pass_both: u64,
    pub fail_both: u64,
    pub agree: u64,
    /// Static rejections that succeed dynamically.
    pub rejected_succeed: u64,
    /// Static admissions that fail dynamically (none in the recorded pilot).
    pub admitted_fail: u64,
}

impl SillCounts {
    /// The compared counts, by ledger name, in the order BD-043 states them.
    #[must_use]
    pub fn named(&self) -> [(&'static str, u64); 5] {
        [
            ("cases_total", self.total),
            ("cases_pass_both", self.pass_both),
            ("cases_fail_both", self.fail_both),
            ("cases_agree", self.agree),
            (
                "static_rejections_succeed_dynamically",
                self.rejected_succeed,
            ),
        ]
    }

    /// True when every case falls in exactly one of the four classes.
    #[must_use]
    pub fn identity_holds(&self) -> bool {
        self.pass_both + self.fail_both + self.rejected_succeed + self.admitted_fail == self.total
            && self.agree == self.pass_both + self.fail_both
    }
}

/// True when this run activates the plant `BD-043:cx-283` via `FROB_PLANTED=frob-conformance/cx-283`.
#[must_use]
pub fn cx_283_planted() -> bool {
    frob_core::planted!(crate::planted::CATALOG, "cx-283")
}

/// Derive the sill counts from the pairs.
///
/// With the plant `BD-043:cx-283`, a static rejection is taken as
/// final: every statically rejected case's dynamic outcome is replaced by a failure before
/// counting, so the recorded 7 / 87 / 94 / 62 read 7 / 149 / 156 / 0.
#[must_use]
pub fn sill_counts(pairs: &[SillPair]) -> SillCounts {
    let mut c = SillCounts::default();
    let planted_cx_283 = cx_283_planted();
    for pair in pairs {
        let dynamic_success = if planted_cx_283 && !pair.static_pass {
            false
        } else {
            pair.dynamic_success
        };
        c.total += 1;
        match (pair.static_pass, dynamic_success) {
            (true, true) => c.pass_both += 1,
            (false, false) => c.fail_both += 1,
            (false, true) => c.rejected_succeed += 1,
            (true, false) => c.admitted_fail += 1,
        }
    }
    c.agree = c.pass_both + c.fail_both;
    c
}

/// The first sill count that disagrees with the ledger's expected value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SillDifference {
    pub name: &'static str,
    pub expected: String,
    pub observed: String,
}

impl fmt::Display for SillDifference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self.name {
            "cases_total" => "cases",
            "cases_pass_both" => "pass both",
            "cases_fail_both" => "fail both",
            "cases_agree" => "agree",
            "static_rejections_succeed_dynamically" => "static rejections succeeding dynamically",
            other => other,
        };
        write!(
            f,
            "{label}: expected {}, observed {}",
            self.expected, self.observed
        )
    }
}

/// Compare the sill counts with the expected values of the sill record, in BD-043's order.
///
/// # Errors
///
/// The first count that is missing from `expected` or differs from it.
pub fn compare_sill(counts: &SillCounts, expected: &[ExpectedValue]) -> Result<(), SillDifference> {
    for (name, value) in counts.named() {
        let observed = value.to_string();
        match expected.iter().find(|e| e.name == name) {
            None => {
                return Err(SillDifference {
                    name,
                    expected: "<missing>".to_owned(),
                    observed,
                });
            }
            Some(exp) if !observed_matches_expected(&observed, exp) => {
                return Err(SillDifference {
                    name,
                    expected: exp.value.clone(),
                    observed,
                });
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// Read the sill pairs from a sill result document (its `sill_pairs` array, each element
/// carrying `static` = `pass` | `fail` and `dynamic` = `success` | `fail`).
///
/// # Errors
///
/// A document that is not admissible JSON, lacks `sill_pairs`, or holds an unknown verdict.
pub fn parse_sill_pairs(bytes: &[u8]) -> Result<Vec<SillPair>, String> {
    let admitted =
        admit(bytes, &JsonLimits::default()).map_err(|e| format!("invalid JSON: {e}"))?;
    let root = &admitted.root().value;
    let items = root
        .get("sill_pairs")
        .and_then(|s| s.value.as_array())
        .ok_or("result document has no `sill_pairs` array")?;
    let field = |item: &Json<'_>, key: &str, idx: usize| -> Result<String, String> {
        item.get(key)
            .and_then(|s| s.value.as_str())
            .map(str::to_owned)
            .ok_or_else(|| format!("sill_pairs[{idx}] lacks string `{key}`"))
    };
    let mut pairs = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        let static_pass = match field(&item.value, "static", idx)?.as_str() {
            "pass" => true,
            "fail" => false,
            other => return Err(format!("sill_pairs[{idx}].static is `{other}`")),
        };
        let dynamic_success = match field(&item.value, "dynamic", idx)?.as_str() {
            "success" => true,
            "fail" => false,
            other => return Err(format!("sill_pairs[{idx}].dynamic is `{other}`")),
        };
        pairs.push(SillPair {
            static_pass,
            dynamic_success,
        });
    }
    Ok(pairs)
}

// ============================================================================
// Pusher ceiling
// ============================================================================

/// The zero-cost-solver ceiling of the pusher harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ceiling {
    /// Specialized full-batch median minus specialized solve-only median (µs).
    pub residual: ExactRat,
    /// Composed full-batch median divided by the residual.
    pub warm: ExactRat,
}

impl Ceiling {
    /// The residual in µs to one decimal place, as the medians are printed.
    #[must_use]
    pub fn residual_us(&self) -> String {
        self.residual.format_decimal_rounded(1).unwrap_or_default()
    }

    /// The ceiling to four decimal places.
    #[must_use]
    pub fn warm_4(&self) -> String {
        self.warm.format_decimal_rounded(4).unwrap_or_default()
    }

    /// The sentence BD-043 records before any speed figure is quoted.
    #[must_use]
    pub fn sentence(&self) -> String {
        format!(
            "no solver could have shown more than {} on this harness",
            self.warm_4()
        )
    }
}

/// residual = specialized full − specialized solve; ceiling = composed full ÷ residual.
///
/// Returns `None` for an unparsable median or a residual that is not positive.
#[must_use]
pub fn zero_cost_ceiling(
    specialized_full_us: &str,
    specialized_solve_us: &str,
    composed_full_us: &str,
) -> Option<Ceiling> {
    let full = parse_exact_rat(specialized_full_us)?;
    let solve = parse_exact_rat(specialized_solve_us)?;
    let composed = parse_exact_rat(composed_full_us)?;
    let residual = ExactRat::new(
        full.num
            .checked_mul(solve.den)?
            .checked_sub(solve.num.checked_mul(full.den)?)?,
        full.den.checked_mul(solve.den)?,
    )?;
    if residual.num <= 0 {
        return None;
    }
    Some(Ceiling {
        residual,
        warm: composed.checked_div(residual)?,
    })
}

// ============================================================================
// Sill receipt licensing of CX-195, CX-263, CX-283
// ============================================================================

/// The catalogue entries the sill receipt licenses, with the registry bead that writes each.
pub const SILL_LICENSED_ENTRIES: [(&str, &str); 3] = [
    ("CX-195", "N19-CX"),
    ("CX-263", "N24-CX"),
    ("CX-283", "N25-CX"),
];

/// What [`license_sill_entries`] did to one entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryState {
    /// `rerun = true` and the receipt are on the entry (set now or already).
    Set,
    /// Not in the catalogue yet; its registry bead writes it with the receipt later.
    Absent { writer: &'static str },
    /// The sill record is not `reproduced`; the entry keeps `rerun = false`.
    LeftFalse { status: RerunStatus },
}

impl fmt::Display for EntryState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Set => f.write_str("set"),
            Self::Absent { writer } => write!(f, "absent: written later by {writer}"),
            Self::LeftFalse { status } => write!(f, "left false: {status}"),
        }
    }
}

/// The state of each of [`SILL_LICENSED_ENTRIES`] after [`license_sill_entries`].
pub type EntryStates = Vec<(&'static str, EntryState)>;

/// Apply the sill receipt to the catalogue text.
///
/// When `status` is `reproduced`, each of [`SILL_LICENSED_ENTRIES`] present in the
/// catalogue gets `rerun = true` and `rerun_receipt = "<receipt>"`; no other line changes,
/// and a second application changes no byte. Otherwise the text is returned unchanged.
///
/// # Errors
///
/// A receipt that is not `blake3:<64 lower hex>`, an entry without a `rerun` line, or an
/// entry that already carries a different receipt.
pub fn license_sill_entries(
    catalogue: &str,
    receipt: &str,
    status: RerunStatus,
) -> Result<(String, EntryStates), String> {
    let hex = receipt
        .strip_prefix("blake3:")
        .ok_or_else(|| format!("receipt `{receipt}` is not `blake3:<hex>`"))?;
    if hex.len() != 64 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(format!(
            "receipt `{receipt}` is not `blake3:<64 lower hex>`"
        ));
    }
    let mut lines: Vec<String> = catalogue.lines().map(str::to_owned).collect();
    let mut states = Vec::with_capacity(SILL_LICENSED_ENTRIES.len());
    for (id, writer) in SILL_LICENSED_ENTRIES {
        let Some((start, end)) = entry_span(&lines, id) else {
            states.push((id, EntryState::Absent { writer }));
            continue;
        };
        if status != RerunStatus::Reproduced {
            states.push((id, EntryState::LeftFalse { status }));
            continue;
        }
        let rerun_at = (start..end)
            .find(|&i| lines[i].starts_with("rerun = "))
            .ok_or_else(|| format!("{id} has no `rerun` line"))?;
        let receipt_at = (start..end).find(|&i| lines[i].starts_with("rerun_receipt = "));
        let wanted = format!("rerun_receipt = \"{receipt}\"");
        if let Some(i) = receipt_at {
            let current = lines[i].as_str();
            if current != "rerun_receipt = \"\"" && current != wanted {
                return Err(format!("{id} already carries `{current}`"));
            }
            lines[i] = wanted;
        } else {
            lines.insert(rerun_at + 1, wanted);
        }
        lines[rerun_at] = "rerun = true".to_owned();
        states.push((id, EntryState::Set));
    }
    let mut out = lines.join("\n");
    if catalogue.ends_with('\n') {
        out.push('\n');
    }
    Ok((out, states))
}

/// Line range `[start, end)` of the `[[cx]]` table whose `id` is `id`.
fn entry_span(lines: &[String], id: &str) -> Option<(usize, usize)> {
    let id_line = format!("id = \"{id}\"");
    let at = lines.iter().position(|l| l.trim() == id_line)?;
    let start = (0..at).rev().find(|&i| lines[i].trim() == "[[cx]]")?;
    let end = (at + 1..lines.len())
        .find(|&i| lines[i].trim_start().starts_with("[["))
        .unwrap_or(lines.len());
    Some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exp(name: &str, value: &str) -> ExpectedValue {
        ExpectedValue {
            name: name.to_owned(),
            value: value.to_owned(),
            kind: "exact".to_owned(),
            min: None,
            max: None,
            unit: Some("cases".to_owned()),
            source_ref: None,
        }
    }

    fn recorded_pairs() -> Vec<SillPair> {
        let mut pairs = Vec::new();
        for (n, static_pass, dynamic_success) in
            [(7, true, true), (87, false, false), (62, false, true)]
        {
            pairs.extend((0..n).map(|_| SillPair {
                static_pass,
                dynamic_success,
            }));
        }
        pairs
    }

    #[test]
    fn sill_counts_follow_the_plant() {
        let c = sill_counts(&recorded_pairs());
        assert!(c.identity_holds());
        let expected = if cx_283_planted() {
            (7, 149, 156, 0)
        } else {
            (7, 87, 94, 62)
        };
        assert_eq!(
            (c.pass_both, c.fail_both, c.agree, c.rejected_succeed),
            expected
        );
        assert_eq!((c.total, c.admitted_fail), (156, 0));
    }

    #[test]
    fn compare_sill_names_first_difference() {
        let expected = [
            exp("cases_total", "156"),
            exp("cases_agree", "94"),
            exp("cases_pass_both", "7"),
            exp("cases_fail_both", "87"),
            exp("static_rejections_succeed_dynamically", "62"),
        ];
        let counts = SillCounts {
            total: 156,
            pass_both: 7,
            fail_both: 149,
            agree: 156,
            rejected_succeed: 0,
            admitted_fail: 0,
        };
        let diff = compare_sill(&counts, &expected).unwrap_err();
        assert_eq!(diff.to_string(), "fail both: expected 87, observed 149");
        let recorded = SillCounts {
            fail_both: 87,
            agree: 94,
            rejected_succeed: 62,
            ..counts
        };
        assert_eq!(compare_sill(&recorded, &expected), Ok(()));
        assert_eq!(
            compare_sill(&recorded, &expected[..4]).unwrap_err().name,
            "static_rejections_succeed_dynamically"
        );
    }

    #[test]
    fn parse_sill_pairs_refuses_unknown_verdicts() {
        let ok = br#"{"sill_pairs":[{"static":"pass","dynamic":"success"},{"static":"fail","dynamic":"fail"}]}"#;
        assert_eq!(parse_sill_pairs(ok).unwrap().len(), 2);
        let bad = br#"{"sill_pairs":[{"static":"maybe","dynamic":"success"}]}"#;
        assert!(
            parse_sill_pairs(bad)
                .unwrap_err()
                .contains("static is `maybe`")
        );
        assert!(parse_sill_pairs(b"{}").is_err());
    }

    #[test]
    fn ceiling_of_the_recorded_medians() {
        let c = zero_cost_ceiling("610.1", "34.4", "842.8").unwrap();
        assert_eq!(c.residual_us(), "575.7");
        assert_eq!(c.warm_4(), "1.4640");
        assert_eq!(
            c.sentence(),
            "no solver could have shown more than 1.4640 on this harness"
        );
        assert!(zero_cost_ceiling("34.4", "34.4", "842.8").is_none());
        assert!(zero_cost_ceiling("x", "34.4", "842.8").is_none());
    }

    const ENTRY: &str = "[[cx]]\nid = \"CX-195\"\nlabel = \"FACT planning pilot PILOT-PT-16 (BD-043)\"\nrerun = false\nrerun_receipt = \"\"\ncontrol_kind = \"mutation\"\n";

    #[test]
    fn licensing_touches_only_rerun_lines_and_is_idempotent() {
        let receipt = format!("blake3:{}", "ab".repeat(32));
        let text = format!("schema = \"x\"\n\n{ENTRY}");
        let (once, states) =
            license_sill_entries(&text, &receipt, RerunStatus::Reproduced).unwrap();
        assert_eq!(states[0], ("CX-195", EntryState::Set));
        assert_eq!(
            states[1],
            ("CX-263", EntryState::Absent { writer: "N24-CX" })
        );
        let changed: Vec<_> = text
            .lines()
            .zip(once.lines())
            .filter(|(a, b)| a != b)
            .collect();
        assert_eq!(changed.len(), 2, "{changed:?}");
        assert!(once.contains(&format!("rerun = true\nrerun_receipt = \"{receipt}\"\n")));
        let (twice, _) = license_sill_entries(&once, &receipt, RerunStatus::Reproduced).unwrap();
        assert_eq!(once, twice);
        let other = format!("blake3:{}", "cd".repeat(32));
        assert!(license_sill_entries(&once, &other, RerunStatus::Reproduced).is_err());
        let (left, states) = license_sill_entries(&text, &receipt, RerunStatus::Differs).unwrap();
        assert_eq!(left, text);
        assert_eq!(states[0].1.to_string(), "left false: differs");
        assert!(license_sill_entries(&text, "blake3:zz", RerunStatus::Reproduced).is_err());
    }
}
