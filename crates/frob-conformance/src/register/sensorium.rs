#![deny(unsafe_code)]

//! Sensorium chapter gate register audit, recorder invariant, and milestone due report
//! (`N20b-21`, §20.21, §20.23, §20.24, §20.25, §38.1, §40).
//!
//! Covers all 18 Sensorium convergence/fidelity/design-comparison gates
//! (`GATE-SENS-01`..`GATE-SENS-18`, including late gates `GATE-SENS-15`..`GATE-SENS-18`)
//! and 4 Sensorium kill gates (`KILL-ALIAS`, `KILL-SCHED`, `KILL-EXPOSURE`,
//! `KILL-VISIBILITY`).
//!
//! Creates no gate or kill record: `registries/gates.toml` (`N40-02`, `N40-10`,
//! `N40-24`, `N40-29`) remains the single authoritative store. All `[[gate]]`
//! owner declarations are read exclusively via `frob_core::contract::read_gate_decls`
//! (`N34x-02`).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr writes (rule L-7).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use frob_core::canon::{CanonError, Canonical, CanonicalBytes, Value as CanonValue, to_canonical};
use frob_core::contract::{ClaimKind, GateDecl, GateRole, read_gate_decls};
use frob_core::testkit::registry::Controls;

use crate::register::kill::KillMode;
use crate::register::milestones::MilestoneId;
use crate::register::row::{Claim, Status};
use crate::register::validate::{GateRow, Kind, Register};
use crate::register_agreement::missing_brief_numbers;
use crate::tiers::GauntletReceipt;

/// Repository-relative path to Sensorium's crate contract holding the 18 owner declarations.
pub const SENSORIUM_CONTRACT_TOML_REL: &str = "crates/frob-sense/contract.toml";

/// Canonical report schema identifier.
pub const SENSORIUM_REPORT_SCHEMA: &str = "frob.register.sensorium/1";

/// Ordered list of all 18 Sensorium gate identifiers (`GATE-SENS-01`..`GATE-SENS-18`).
pub const SENSORIUM_GATE_IDS: [&str; 18] = [
    "GATE-SENS-01",
    "GATE-SENS-02",
    "GATE-SENS-03",
    "GATE-SENS-04",
    "GATE-SENS-05",
    "GATE-SENS-06",
    "GATE-SENS-07",
    "GATE-SENS-08",
    "GATE-SENS-09",
    "GATE-SENS-10",
    "GATE-SENS-11",
    "GATE-SENS-12",
    "GATE-SENS-13",
    "GATE-SENS-14",
    "GATE-SENS-15",
    "GATE-SENS-16",
    "GATE-SENS-17",
    "GATE-SENS-18",
];

/// Late Sensorium gates folded in by `N40-10`.
pub const SENSORIUM_LATE_GATE_IDS: [&str; 4] = [
    "GATE-SENS-15",
    "GATE-SENS-16",
    "GATE-SENS-17",
    "GATE-SENS-18",
];

/// Ordered list of the 4 Sensorium kill-gate identifiers (`N40-24`, `N40-29`).
pub const SENSORIUM_KILL_IDS: [&str; 4] = [
    "KILL-ALIAS",
    "KILL-SCHED",
    "KILL-EXPOSURE",
    "KILL-VISIBILITY",
];

/// Per-milestone part specification with its single recording bead (`N38b-19`, `N20b-21`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SensoriumPartSpec {
    pub milestone: &'static str,
    pub register_scope: &'static str,
    pub recorded_by: &'static str,
}

/// Authoritative chapter-side specification of one Sensorium convergence gate (`N20b-21`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SensoriumGateSpec {
    pub id: &'static str,
    pub claim: Claim,
    pub section: &'static str,
    pub parts: &'static [SensoriumPartSpec],
    pub measured_by: &'static [&'static str],
    pub expected_controls: &'static [&'static str],
    pub expected_tiers: &'static [&'static str],
    pub kill_gate: Option<&'static str>,
    pub discrepancy_note_needle: Option<&'static str>,
}

/// Authoritative chapter-side specification of one Sensorium kill gate (`N20b-21`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SensoriumKillSpec {
    pub id: &'static str,
    pub decided: &'static str,
    pub mode: KillMode,
    pub deciding_bead: &'static str,
    pub recording_bead: &'static str,
    pub pilot_bead: Option<&'static str>,
    pub reads: &'static [&'static str],
}

/// All 18 Sensorium gate specifications (`N20b-21`, including Round-4 notes 1 & 2).
pub const SENSORIUM_GATE_SPECS: [SensoriumGateSpec; 18] = [
    SensoriumGateSpec {
        id: "GATE-SENS-01",
        claim: Claim::KnownAnswer,
        section: "20.21",
        parts: &[SensoriumPartSpec {
            milestone: "M2",
            register_scope: "",
            recorded_by: "N20b-22",
        }],
        measured_by: &["BD-099", "BD-187", "N20b-44", "N20b-22"],
        expected_controls: &["NC-1505", "NC-1506"],
        expected_tiers: &["G1:host", "G1:referee", "G1:cuda", "G1:metal"],
        kill_gate: None,
        discrepancy_note_needle: None,
    },
    SensoriumGateSpec {
        id: "GATE-SENS-02",
        claim: Claim::Fidelity,
        section: "20.21",
        parts: &[SensoriumPartSpec {
            milestone: "M2",
            register_scope: "",
            recorded_by: "N20b-22",
        }],
        measured_by: &["BD-187", "N20b-22"],
        expected_controls: &["NC-1507"],
        expected_tiers: &["G2:host", "G5:host", "G2:cuda", "G2:metal"],
        kill_gate: None,
        discrepancy_note_needle: None,
    },
    SensoriumGateSpec {
        id: "GATE-SENS-03",
        claim: Claim::KnownAnswer,
        section: "20.21",
        parts: &[SensoriumPartSpec {
            milestone: "M2",
            register_scope: "",
            recorded_by: "N20b-15",
        }],
        measured_by: &["BD-215", "N20b-15"],
        expected_controls: &["NC-1500"],
        expected_tiers: &["G3:host", "G5:host"],
        kill_gate: None,
        discrepancy_note_needle: None,
    },
    SensoriumGateSpec {
        id: "GATE-SENS-04",
        claim: Claim::KnownAnswer,
        section: "20.21",
        parts: &[
            SensoriumPartSpec {
                milestone: "M1",
                register_scope: "CPU",
                recorded_by: "N20a-44",
            },
            SensoriumPartSpec {
                milestone: "M2",
                register_scope: "every tier",
                recorded_by: "BD-189",
            },
        ],
        measured_by: &["N20a-44", "BD-078", "N20a-06", "BD-189"],
        expected_controls: &["NC-1487", "NC-1488", "NC-1508"],
        expected_tiers: &["G0:host", "G1:host", "G1:referee", "G1:cuda", "G1:metal"],
        kill_gate: Some("KILL-SCHED"),
        discrepancy_note_needle: None,
    },
    SensoriumGateSpec {
        id: "GATE-SENS-05",
        claim: Claim::KnownAnswer,
        section: "20.21",
        parts: &[
            SensoriumPartSpec {
                milestone: "M1",
                register_scope: "CPU",
                recorded_by: "N20a-44",
            },
            SensoriumPartSpec {
                milestone: "M2",
                register_scope: "every tier",
                recorded_by: "BD-189",
            },
        ],
        measured_by: &["N20a-44", "BD-098", "BD-189"],
        expected_controls: &["NC-1509"],
        expected_tiers: &["G5:host", "G5:cuda", "G5:metal"],
        kill_gate: None,
        discrepancy_note_needle: None,
    },
    SensoriumGateSpec {
        id: "GATE-SENS-06",
        claim: Claim::KnownAnswer,
        section: "20.21",
        parts: &[SensoriumPartSpec {
            milestone: "M2",
            register_scope: "",
            recorded_by: "BD-188",
        }],
        measured_by: &["BD-188"],
        expected_controls: &["NC-1489", "NC-1510"],
        expected_tiers: &["G1:host", "G1:cuda", "G1:metal"],
        kill_gate: Some("KILL-EXPOSURE"),
        discrepancy_note_needle: None,
    },
    SensoriumGateSpec {
        id: "GATE-SENS-07",
        claim: Claim::KnownAnswer,
        section: "20.21",
        parts: &[SensoriumPartSpec {
            milestone: "M3",
            register_scope: "",
            recorded_by: "BD-237",
        }],
        measured_by: &["BD-237"],
        expected_controls: &["NC-1490", "NC-1491", "NC-1511"],
        expected_tiers: &["G1:host", "G1:cuda", "G1:metal"],
        kill_gate: None,
        discrepancy_note_needle: None,
    },
    SensoriumGateSpec {
        id: "GATE-SENS-08",
        claim: Claim::KnownAnswer,
        section: "20.21",
        parts: &[
            SensoriumPartSpec {
                milestone: "M1",
                register_scope: "docking rows",
                recorded_by: "BD-120",
            },
            SensoriumPartSpec {
                milestone: "M3",
                register_scope: "",
                recorded_by: "BD-239",
            },
        ],
        measured_by: &["BD-120", "BD-239"],
        expected_controls: &["NC-1492", "NC-1512"],
        expected_tiers: &["G1:host", "G1:referee"],
        kill_gate: None,
        discrepancy_note_needle: Some("docking rows"),
    },
    SensoriumGateSpec {
        id: "GATE-SENS-09",
        claim: Claim::KnownAnswer,
        section: "20.21",
        parts: &[
            SensoriumPartSpec {
                milestone: "M1",
                register_scope: "docking rows",
                recorded_by: "BD-134",
            },
            SensoriumPartSpec {
                milestone: "M3",
                register_scope: "",
                recorded_by: "BD-240",
            },
        ],
        measured_by: &["BD-134", "BD-240", "N20b-13"],
        expected_controls: &["NC-0618", "NC-1492", "NC-1493", "NC-1494", "NC-1513"],
        expected_tiers: &["G0:host", "G1:host"],
        kill_gate: Some("KILL-ALIAS"),
        discrepancy_note_needle: None,
    },
    SensoriumGateSpec {
        id: "GATE-SENS-10",
        claim: Claim::KnownAnswer,
        section: "20.21",
        parts: &[SensoriumPartSpec {
            milestone: "M3",
            register_scope: "",
            recorded_by: "N20b-03",
        }],
        measured_by: &["BD-241", "N20b-01", "N20b-02", "N20b-03"],
        expected_controls: &["NC-1495"],
        expected_tiers: &["G1:host"],
        kill_gate: None,
        discrepancy_note_needle: None,
    },
    SensoriumGateSpec {
        id: "GATE-SENS-11",
        claim: Claim::KnownAnswer,
        section: "20.21",
        parts: &[SensoriumPartSpec {
            milestone: "M3",
            register_scope: "",
            recorded_by: "N20b-07",
        }],
        measured_by: &["BD-242", "N20b-04", "N20b-05", "N20b-06", "N20b-07"],
        expected_controls: &["NC-0619", "NC-1496", "NC-1497"],
        expected_tiers: &["G1:host"],
        kill_gate: None,
        discrepancy_note_needle: None,
    },
    SensoriumGateSpec {
        id: "GATE-SENS-12",
        claim: Claim::KnownAnswer,
        section: "20.21",
        parts: &[
            SensoriumPartSpec {
                milestone: "M1",
                register_scope: "CPU",
                recorded_by: "N20b-11",
            },
            SensoriumPartSpec {
                milestone: "M2",
                register_scope: "every tier",
                recorded_by: "BD-215",
            },
        ],
        measured_by: &["BD-119", "N20b-11", "N20b-12", "BD-215"],
        expected_controls: &["NC-1514"],
        expected_tiers: &["G3:host", "G3:cuda", "G3:metal"],
        kill_gate: None,
        discrepancy_note_needle: None,
    },
    SensoriumGateSpec {
        id: "GATE-SENS-13",
        claim: Claim::KnownAnswer,
        section: "20.21",
        parts: &[SensoriumPartSpec {
            milestone: "M2",
            register_scope: "",
            recorded_by: "BD-190",
        }],
        measured_by: &["BD-190", "N20b-13", "N20b-14"],
        expected_controls: &["NC-1494", "NC-1498", "NC-1499", "NC-1515"],
        expected_tiers: &["G1:host", "G1:cuda", "G1:metal"],
        kill_gate: None,
        discrepancy_note_needle: Some("327 of 344"),
    },
    SensoriumGateSpec {
        id: "GATE-SENS-14",
        claim: Claim::KnownAnswer,
        section: "20.21",
        parts: &[SensoriumPartSpec {
            milestone: "M3",
            register_scope: "",
            recorded_by: "BD-238",
        }],
        measured_by: &["BD-238"],
        expected_controls: &["NC-1516"],
        expected_tiers: &["G1:host", "G4:host"],
        kill_gate: None,
        discrepancy_note_needle: None,
    },
    SensoriumGateSpec {
        id: "GATE-SENS-15",
        claim: Claim::KnownAnswer,
        section: "20.23",
        parts: &[SensoriumPartSpec {
            milestone: "M2",
            register_scope: "",
            recorded_by: "N20b-31",
        }],
        measured_by: &["N20b-28", "N20b-29", "N20b-30", "N20b-31"],
        expected_controls: &["NC-1501"],
        expected_tiers: &["G1:host", "G1:referee"],
        kill_gate: None,
        discrepancy_note_needle: None,
    },
    SensoriumGateSpec {
        id: "GATE-SENS-16",
        claim: Claim::KnownAnswer,
        section: "20.24",
        parts: &[SensoriumPartSpec {
            milestone: "M3",
            register_scope: "",
            recorded_by: "N20b-34",
        }],
        measured_by: &["N20b-32", "N20b-33", "N20b-34"],
        expected_controls: &["NC-1502"],
        expected_tiers: &["G1:host", "G1:cuda", "G1:metal"],
        kill_gate: None,
        discrepancy_note_needle: None,
    },
    SensoriumGateSpec {
        id: "GATE-SENS-17",
        claim: Claim::DesignComparison,
        section: "20.24",
        parts: &[SensoriumPartSpec {
            milestone: "M4",
            register_scope: "",
            recorded_by: "N20b-37",
        }],
        measured_by: &["N20b-37", "N20b-36"],
        expected_controls: &["NC-1517"],
        expected_tiers: &["G1:host"],
        kill_gate: Some("KILL-VISIBILITY"),
        discrepancy_note_needle: None,
    },
    SensoriumGateSpec {
        id: "GATE-SENS-18",
        claim: Claim::KnownAnswer,
        section: "20.25",
        parts: &[SensoriumPartSpec {
            milestone: "M2",
            register_scope: "",
            recorded_by: "N20b-42",
        }],
        measured_by: &["N20b-39", "N20b-40", "N20b-41", "N20b-42"],
        expected_controls: &["NC-1503", "NC-1504", "NC-1518", "NC-1519"],
        expected_tiers: &["G1:host", "G1:referee"],
        kill_gate: None,
        discrepancy_note_needle: None,
    },
];

/// All 4 Sensorium kill-gate specifications (`N20b-21`).
pub const SENSORIUM_KILL_SPECS: [SensoriumKillSpec; 4] = [
    SensoriumKillSpec {
        id: "KILL-ALIAS",
        decided: "M3",
        mode: KillMode::Exit,
        deciding_bead: "N20a-43",
        recording_bead: "BD-240",
        pilot_bead: Some("N20a-42"),
        reads: &["GATE-SENS-09"],
    },
    SensoriumKillSpec {
        id: "KILL-SCHED",
        decided: "M2",
        mode: KillMode::Exit,
        deciding_bead: "N20a-11",
        recording_bead: "BD-189",
        pilot_bead: Some("N20a-09"),
        reads: &["PILOT-C-19"],
    },
    SensoriumKillSpec {
        id: "KILL-EXPOSURE",
        decided: "M2",
        mode: KillMode::Exit,
        deciding_bead: "N20a-27",
        recording_bead: "BD-188",
        pilot_bead: Some("N20a-25"),
        reads: &[],
    },
    SensoriumKillSpec {
        id: "KILL-VISIBILITY",
        decided: "M4",
        mode: KillMode::Exit,
        deciding_bead: "N20b-38",
        recording_bead: "N20b-38",
        pilot_bead: Some("N20a-35"),
        reads: &["PILOT-SENSE-02", "GATE-SENS-17"],
    },
];

/// One Sensorium audit violation (`N20b-21`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SensoriumFinding {
    pub id: String,
    pub code: String,
    pub detail: String,
}

impl SensoriumFinding {
    fn new(id: impl Into<String>, code: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            code: code.into(),
            detail: detail.into(),
        }
    }
}

/// Summary of one Sensorium gate or kill row for status reporting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SensoriumRowStatus {
    pub id: String,
    pub kind: String,
    pub milestone: String,
    pub status: String,
    pub controls: Vec<String>,
    pub tiers: Vec<String>,
    pub receipts: Vec<String>,
    pub measured_by: Vec<String>,
}

/// One milestone part entry in the Sensorium exit due-unmeasured report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SensoriumPartStatus {
    pub gate_id: String,
    pub milestone: String,
    pub scope: String,
    pub status: String,
    pub recorded_by: String,
    pub receipts: Vec<String>,
    pub is_due: bool,
    pub is_measured: bool,
}

/// Milestone exit report listing measured, due-unmeasured (`not-run`), and future parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SensoriumDueReport {
    pub milestone: String,
    pub parts: Vec<SensoriumPartStatus>,
    pub measured_count: usize,
    pub due_not_run_count: usize,
    pub not_yet_due_count: usize,
}

impl SensoriumDueReport {
    /// True iff zero due Sensorium parts lack a receipt at this milestone exit.
    #[must_use]
    pub fn exit_ready(&self) -> bool {
        self.due_not_run_count == 0
    }

    /// Due parts that lack a receipt (and therefore block the milestone exit).
    #[must_use]
    pub fn due_unmeasured(&self) -> Vec<&SensoriumPartStatus> {
        self.parts
            .iter()
            .filter(|p| p.is_due && !p.is_measured)
            .collect()
    }

    /// Render deterministic human-readable report lines for `--nocapture` or logs.
    #[must_use]
    pub fn render_lines(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "sensorium_gates_report milestone={} measured={} due_not_run={} not_yet_due={}\n",
            self.milestone, self.measured_count, self.due_not_run_count, self.not_yet_due_count
        ));
        for p in &self.parts {
            let bucket = if !p.is_due {
                "not-yet-due"
            } else if p.is_measured {
                "measured"
            } else {
                "due-not-run"
            };
            let scope = if p.scope.is_empty() {
                "whole"
            } else {
                p.scope.as_str()
            };
            let recs = if p.receipts.is_empty() {
                "none".to_owned()
            } else {
                p.receipts.join(",")
            };
            out.push_str(&format!(
                "  {} | {} ({}) | status={} | bucket={} | recorded_by={} | receipts={}\n",
                p.gate_id, p.milestone, scope, p.status, bucket, p.recorded_by, recs
            ));
        }
        out
    }
}

/// Complete deterministic D0 Sensorium register audit report (`N20b-21`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SensoriumGatesReport {
    pub gate_count: usize,
    pub kill_count: usize,
    pub rows: Vec<SensoriumRowStatus>,
    pub findings: Vec<SensoriumFinding>,
}

impl SensoriumGatesReport {
    /// True iff zero findings were emitted.
    #[must_use]
    pub fn ok(&self) -> bool {
        self.findings.is_empty()
    }

    /// Render deterministic canonical JSON (`frob.register.sensorium/1`).
    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, CanonError> {
        to_canonical(self)
    }

    /// Render one status line per Sensorium row (18 gates + 4 kills).
    #[must_use]
    pub fn render_status_lines(&self) -> String {
        let mut out = String::new();
        for row in &self.rows {
            let ctrls = if row.controls.is_empty() {
                "none".to_owned()
            } else {
                row.controls.join(",")
            };
            let tiers = if row.tiers.is_empty() {
                "none".to_owned()
            } else {
                row.tiers.join(",")
            };
            let receipts = if row.receipts.is_empty() {
                "none".to_owned()
            } else {
                row.receipts.join(",")
            };
            out.push_str(&format!(
                "{} | kind={} | ms={} | status={} | controls={} | tiers={} | receipts={}\n",
                row.id, row.kind, row.milestone, row.status, ctrls, tiers, receipts
            ));
        }
        out
    }
}

impl Canonical for SensoriumGatesReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.array("findings", |a| {
                for f in &self.findings {
                    a.push_object(|fo| {
                        fo.str("code", &f.code)?;
                        fo.str("detail", &f.detail)?;
                        fo.str("id", &f.id)?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.int53("gate_count", i64::try_from(self.gate_count).unwrap_or(0))?;
            o.int53("kill_count", i64::try_from(self.kill_count).unwrap_or(0))?;
            o.bool("ok", self.ok())?;
            o.array("rows", |a| {
                for r in &self.rows {
                    a.push_object(|ro| {
                        ro.array("controls", |ca| {
                            for c in &r.controls {
                                ca.push_str(c);
                            }
                            Ok(())
                        })?;
                        ro.str("id", &r.id)?;
                        ro.str("kind", &r.kind)?;
                        ro.array("measured_by", |ma| {
                            for m in &r.measured_by {
                                ma.push_str(m);
                            }
                            Ok(())
                        })?;
                        ro.str("milestone", &r.milestone)?;
                        ro.array("receipts", |ra| {
                            for rec in &r.receipts {
                                ra.push_str(rec);
                            }
                            Ok(())
                        })?;
                        ro.str("status", &r.status)?;
                        ro.array("tiers", |ta| {
                            for t in &r.tiers {
                                ta.push_str(t);
                            }
                            Ok(())
                        })?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.str("schema", SENSORIUM_REPORT_SCHEMA)?;
            Ok(())
        })
    }
}

/// Load the Sensorium owner `[[gate]]` declarations from `crates/frob-sense/contract.toml`.
pub fn load_sensorium_declarations(repo_root: &Path) -> Result<Vec<GateDecl>, String> {
    let path = repo_root.join(SENSORIUM_CONTRACT_TOML_REL);
    read_gate_decls(&path).map_err(|errs| {
        let msgs: Vec<String> = errs.iter().map(ToString::to_string).collect();
        format!("read {}: {}", path.display(), msgs.join("; "))
    })
}

/// Parse the `recorded_by: M1=..., M2=...` assignments declared in a gate's `notes`.
///
/// Returns a map from milestone tag (`M0`..`M8`) to all listed recording bead keys (preserving
/// duplicates so multi-recorder violations can be rejected cleanly).
#[must_use]
pub fn parse_recorded_by_from_notes(notes: &str) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let Some(pos) = notes.find("recorded_by:") else {
        return out;
    };
    let rest = &notes[pos + "recorded_by:".len()..];
    let clause = rest
        .split('.')
        .next()
        .unwrap_or(rest)
        .split('(')
        .next()
        .unwrap_or(rest);
    for seg in clause.split(',') {
        let trimmed = seg.trim();
        let Some((ms_raw, beads_raw)) = trimmed.split_once('=') else {
            continue;
        };
        let ms = ms_raw.trim().to_owned();
        if ms.is_empty() {
            continue;
        }
        let entry = out.entry(ms).or_default();
        for tok in beads_raw.split(|c: char| c == '+' || c == '/' || c.is_whitespace()) {
            let b = tok.trim();
            if !b.is_empty() {
                entry.push(b.to_owned());
            }
        }
    }
    out
}

/// Validate that every milestone part of every Sensorium gate declaration names exactly one
/// `recorded_by` bead and that bead appears in the declaration's `measured_by` list (`N20b-21`).
#[must_use]
pub fn check_part_recorders(decls: &[GateDecl]) -> Vec<SensoriumFinding> {
    let mut findings = Vec::new();
    let by_id: BTreeMap<&str, &GateDecl> = decls
        .iter()
        .filter(|d| d.role == GateRole::Owner)
        .map(|d| (d.id.as_str(), d))
        .collect();

    for spec in &SENSORIUM_GATE_SPECS {
        let Some(decl) = by_id.get(spec.id) else {
            findings.push(SensoriumFinding::new(
                spec.id,
                "missing-declaration",
                "owner [[gate]] declaration absent from crates/frob-sense/contract.toml",
            ));
            continue;
        };
        let notes = decl.chapter.notes.as_deref().unwrap_or("");
        let parsed = parse_recorded_by_from_notes(notes);
        let measured_set: BTreeSet<&str> = decl
            .chapter
            .measured_by
            .iter()
            .map(String::as_str)
            .collect();

        for part in spec.parts {
            let Some(recorders) = parsed.get(part.milestone) else {
                findings.push(SensoriumFinding::new(
                    spec.id,
                    "missing-recorder",
                    format!(
                        "milestone part {} has no recorded_by bead in declaration notes",
                        part.milestone
                    ),
                ));
                continue;
            };
            if recorders.len() != 1 {
                findings.push(SensoriumFinding::new(
                    spec.id,
                    "recorder-count-invalid",
                    format!(
                        "milestone part {} must name exactly 1 recorded_by bead, found {}: {:?}",
                        part.milestone,
                        recorders.len(),
                        recorders
                    ),
                ));
                continue;
            }
            let rec = &recorders[0];
            if rec != part.recorded_by {
                findings.push(SensoriumFinding::new(
                    spec.id,
                    "recorder-mismatch",
                    format!(
                        "milestone part {} recorded_by `{rec}` != expected `{}`",
                        part.milestone, part.recorded_by
                    ),
                ));
            }
            if !measured_set.contains(rec.as_str()) {
                findings.push(SensoriumFinding::new(
                    spec.id,
                    "recorder-not-in-measured-by",
                    format!(
                        "milestone part {} recorded_by `{rec}` is not listed in measured_by {:?}",
                        part.milestone, decl.chapter.measured_by
                    ),
                ));
            }
        }
    }
    findings
}

/// Extract a normalized plant stem from a control record for duplicate-plant detection (`N20b-21`).
fn normalized_plant_key(ctrl: &frob_core::testkit::registry::Control) -> Option<String> {
    if let Some(feat) = ctrl
        .feature
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(feat.to_ascii_lowercase());
    }
    if let Some(fix) = ctrl
        .fixture
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let stem = fix.rsplit('/').next().unwrap_or(fix);
        return Some(stem.to_ascii_lowercase());
    }
    let target = ctrl.target.trim();
    if let Some((_, stem)) = target.rsplit_once(':')
        && !stem.trim().is_empty()
    {
        return Some(stem.trim().to_ascii_lowercase());
    }
    None
}

/// Check that no two Sensorium controls register the same plant (`N20b-21` `no_duplicate_plant`).
#[must_use]
pub fn check_no_duplicate_sensorium_plants(
    controls: &[frob_core::testkit::registry::Control],
) -> Vec<SensoriumFinding> {
    let mut findings = Vec::new();
    let mut seen_by_plant: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for c in controls {
        let touches_sens =
            c.seed.starts_with("GATE-SENS-") || c.gate.iter().any(|g| g.starts_with("GATE-SENS-"));
        if !touches_sens {
            continue;
        }
        if let Some(plant) = normalized_plant_key(c) {
            seen_by_plant.entry(plant).or_default().push(c.id.clone());
        }
    }

    for (plant, ids) in seen_by_plant {
        if ids.len() > 1 {
            findings.push(SensoriumFinding::new(
                ids.join(","),
                "duplicate-plant",
                format!(
                    "plant `{plant}` is registered by {} distinct controls ({}); each mutation has exactly one NC record",
                    ids.len(),
                    ids.join(", ")
                ),
            ));
        }
    }
    findings
}

/// Validate that a `GauntletReceipt` carries measured values, commit, hardware fingerprint,
/// and seed, and does not repeat a gate's target text verbatim (`N20b-21`).
pub fn validate_sensorium_receipt(
    receipt: &GauntletReceipt,
    target_threshold: Option<&str>,
) -> Result<(), SensoriumFinding> {
    if receipt.commit.trim().is_empty() {
        return Err(SensoriumFinding::new(
            receipt.tier.as_str(),
            "receipt-missing-commit",
            "recorded receipt must carry a non-empty commit hash",
        ));
    }
    if receipt.fingerprint.trim().is_empty() {
        return Err(SensoriumFinding::new(
            receipt.tier.as_str(),
            "receipt-missing-hardware-fingerprint",
            "recorded receipt must carry a non-empty hardware fingerprint",
        ));
    }
    let mut measured_entries = 0usize;
    let norm_target = target_threshold.map(normalize_ws);
    for entry in &receipt.entries {
        if let Some(m) = &entry.measured {
            let val = m.value.trim();
            if val.is_empty() {
                return Err(SensoriumFinding::new(
                    &entry.id,
                    "receipt-empty-measured-value",
                    format!("entry `{}` carries an empty measured value", entry.id),
                ));
            }
            if let Some(ref nt) = norm_target
                && !nt.is_empty()
                && normalize_ws(val) == *nt
            {
                return Err(SensoriumFinding::new(
                    &entry.id,
                    "receipt-copied-target-text",
                    format!(
                        "entry `{}` repeats target threshold text verbatim in place of a measured value",
                        entry.id
                    ),
                ));
            }
            measured_entries += 1;
        }
    }
    if measured_entries == 0 {
        return Err(SensoriumFinding::new(
            receipt.tier.as_str(),
            "receipt-missing-measured-values",
            "recorded receipt contains zero entries with measured values",
        ));
    }
    Ok(())
}

/// Compute the milestone exit due-unmeasured report for all 18 Sensorium gates at `milestone`.
#[must_use]
pub fn sensorium_due_report(reg: &Register, milestone: MilestoneId) -> SensoriumDueReport {
    let target_ord = milestone.ord();
    let mut parts = Vec::new();
    let mut measured_count = 0usize;
    let mut due_not_run_count = 0usize;
    let mut not_yet_due_count = 0usize;

    for spec in &SENSORIUM_GATE_SPECS {
        let row = reg.get(spec.id);
        for (idx, pspec) in spec.parts.iter().enumerate() {
            let live_part = row.and_then(|r| r.parts.get(idx));
            let part_ms = live_part.map_or(pspec.milestone, |p| p.milestone.as_str());
            let part_ord = MilestoneId::parse(part_ms).map_or(u8::MAX, MilestoneId::ord);
            let is_due = part_ord <= target_ord;
            let status = live_part.map_or(Status::NotRun, |p| p.status);
            let receipts = live_part.map(|p| p.evidence.clone()).unwrap_or_default();
            let is_measured = status != Status::NotRun && !receipts.is_empty();
            let scope = live_part
                .and_then(|p| p.scope.clone())
                .unwrap_or_else(|| pspec.register_scope.to_owned());

            if !is_due {
                not_yet_due_count += 1;
            } else if is_measured {
                measured_count += 1;
            } else {
                due_not_run_count += 1;
            }

            parts.push(SensoriumPartStatus {
                gate_id: spec.id.to_owned(),
                milestone: part_ms.to_owned(),
                scope,
                status: status.as_str().to_owned(),
                recorded_by: pspec.recorded_by.to_owned(),
                receipts,
                is_due,
                is_measured,
            });
        }
    }

    SensoriumDueReport {
        milestone: milestone.as_str().to_owned(),
        parts,
        measured_count,
        due_not_run_count,
        not_yet_due_count,
    }
}

/// Run the full D0 Sensorium gate register audit (`N20b-21`).
#[must_use]
pub fn check_sensorium_gates(
    reg: &Register,
    decls: &[GateDecl],
    controls: &Controls,
) -> SensoriumGatesReport {
    let mut findings = Vec::new();
    let mut rows = Vec::with_capacity(SENSORIUM_GATE_IDS.len() + SENSORIUM_KILL_IDS.len());

    // 1. Duplicate and presence check across all 22 rows.
    let mut counts_by_id: BTreeMap<&str, usize> = BTreeMap::new();
    for g in &reg.gates {
        *counts_by_id.entry(g.id.as_str()).or_insert(0) += 1;
    }
    for id in SENSORIUM_GATE_IDS.iter().chain(SENSORIUM_KILL_IDS.iter()) {
        let n = counts_by_id.get(*id).copied().unwrap_or(0);
        if n == 0 {
            findings.push(SensoriumFinding::new(
                *id,
                "missing-row",
                format!("Sensorium row `{id}` is missing from registries/gates.toml"),
            ));
        } else if n > 1 {
            findings.push(SensoriumFinding::new(
                *id,
                "duplicate-id",
                format!("Sensorium row `{id}` appears {n} times in registries/gates.toml"),
            ));
        }
    }

    // 2. Index owner declarations.
    let mut decl_by_id: BTreeMap<&str, &GateDecl> = BTreeMap::new();
    for d in decls {
        if d.role == GateRole::Owner {
            if decl_by_id.insert(d.id.as_str(), d).is_some() {
                findings.push(SensoriumFinding::new(
                    &d.id,
                    "duplicate-declaration",
                    "duplicate owner [[gate]] declaration in crates/frob-sense/contract.toml",
                ));
            }
        }
    }

    // 3. Audit all 18 convergence/fidelity/design-comparison gates.
    for spec in &SENSORIUM_GATE_SPECS {
        let Some(row) = reg.get(spec.id) else {
            continue;
        };
        audit_gate_row(
            spec,
            row,
            decl_by_id.get(spec.id).copied(),
            controls,
            &mut findings,
        );

        let receipts: Vec<String> = row
            .parts
            .iter()
            .flat_map(|p| p.evidence.iter().cloned())
            .collect();
        let status = row
            .parts
            .first()
            .map_or_else(|| "not-run".to_owned(), |p| p.status.as_str().to_owned());
        rows.push(SensoriumRowStatus {
            id: spec.id.to_owned(),
            kind: "convergence".to_owned(),
            milestone: row.milestone.clone().unwrap_or_default(),
            status,
            controls: row.controls.clone(),
            tiers: row.tier.clone(),
            receipts,
            measured_by: spec.measured_by.iter().map(|s| (*s).to_owned()).collect(),
        });
    }

    // 4. Audit all 4 kill gates.
    for kspec in &SENSORIUM_KILL_SPECS {
        let Some(row) = reg.get(kspec.id) else {
            continue;
        };
        if row.kind != Kind::Kill {
            findings.push(SensoriumFinding::new(
                kspec.id,
                "wrong-kind",
                format!("expected kind = kill, found {:?}", row.kind),
            ));
        }
        if let Some(kf) = &row.kill {
            if kf.decided != kspec.decided {
                findings.push(SensoriumFinding::new(
                    kspec.id,
                    "kill-decided-mismatch",
                    format!(
                        "kill decided `{}` != expected `{}`",
                        kf.decided, kspec.decided
                    ),
                ));
            }
            if kf.mode != kspec.mode {
                findings.push(SensoriumFinding::new(
                    kspec.id,
                    "kill-mode-mismatch",
                    format!("kill mode {:?} != expected {:?}", kf.mode, kspec.mode),
                ));
            }
            let live_reads: BTreeSet<&str> = kf.reads.iter().map(String::as_str).collect();
            let want_reads: BTreeSet<&str> = kspec.reads.iter().copied().collect();
            if live_reads != want_reads {
                findings.push(SensoriumFinding::new(
                    kspec.id,
                    "kill-reads-mismatch",
                    format!("kill reads {live_reads:?} != expected {want_reads:?}"),
                ));
            }
        } else {
            findings.push(SensoriumFinding::new(
                kspec.id,
                "missing-kill-fields",
                "kill row lacks kill fields",
            ));
        }
        rows.push(SensoriumRowStatus {
            id: kspec.id.to_owned(),
            kind: "kill".to_owned(),
            milestone: kspec.decided.to_owned(),
            status: "not-reached".to_owned(),
            controls: Vec::new(),
            tiers: Vec::new(),
            receipts: Vec::new(),
            measured_by: vec![kspec.deciding_bead.to_owned()],
        });
    }

    // 5. Enforce single-plant and one-recorder-per-part invariants.
    findings.extend(check_no_duplicate_sensorium_plants(controls.all()));
    findings.extend(check_part_recorders(decls));

    findings.sort();
    findings.dedup();

    SensoriumGatesReport {
        gate_count: SENSORIUM_GATE_IDS.len(),
        kill_count: SENSORIUM_KILL_IDS.len(),
        rows,
        findings,
    }
}

fn audit_gate_row(
    spec: &SensoriumGateSpec,
    row: &GateRow,
    decl: Option<&GateDecl>,
    controls: &Controls,
    findings: &mut Vec<SensoriumFinding>,
) {
    if row.kind != Kind::Convergence {
        findings.push(SensoriumFinding::new(
            spec.id,
            "wrong-kind",
            format!("expected kind = convergence, found {:?}", row.kind),
        ));
    }
    if row.claim != Some(spec.claim) {
        findings.push(SensoriumFinding::new(
            spec.id,
            "claim-mismatch",
            format!("claim {:?} != expected {:?}", row.claim, spec.claim),
        ));
    }

    // Check controls: non-empty, exact expected set, bidirectional resolution.
    if row.controls.is_empty() {
        findings.push(SensoriumFinding::new(
            spec.id,
            "no-control",
            format!("gate `{}` has no registered negative control", spec.id),
        ));
    } else {
        let live_set: BTreeSet<&str> = row.controls.iter().map(String::as_str).collect();
        let want_set: BTreeSet<&str> = spec.expected_controls.iter().copied().collect();
        if live_set != want_set {
            findings.push(SensoriumFinding::new(
                spec.id,
                "controls-mismatch",
                format!("controls {live_set:?} != expected {want_set:?}"),
            ));
        }
        for cid in &row.controls {
            match controls.get(cid) {
                None => findings.push(SensoriumFinding::new(
                    spec.id,
                    "dangling-control",
                    format!("control `{cid}` not found in controls.toml"),
                )),
                Some(ctrl) => {
                    if !ctrl.gate.iter().any(|g| g == spec.id) {
                        findings.push(SensoriumFinding::new(
                            spec.id,
                            "one-way-link",
                            format!(
                                "control `{cid}` does not list `{}` in its gate field",
                                spec.id
                            ),
                        ));
                    }
                }
            }
        }
    }

    // Check concrete tiers.
    if row.tier.is_empty() || row.tier.iter().any(|t| t == "unassigned") {
        findings.push(SensoriumFinding::new(
            spec.id,
            "unassigned-tier",
            format!(
                "gate `{}` has unassigned or empty tiers: {:?}",
                spec.id, row.tier
            ),
        ));
    } else {
        let live_tiers: BTreeSet<&str> = row.tier.iter().map(String::as_str).collect();
        let want_tiers: BTreeSet<&str> = spec.expected_tiers.iter().copied().collect();
        if live_tiers != want_tiers {
            findings.push(SensoriumFinding::new(
                spec.id,
                "tiers-mismatch",
                format!("tiers {live_tiers:?} != expected {want_tiers:?}"),
            ));
        }
    }

    // Check milestone split structure.
    let reg_ms: Vec<&str> = row.parts.iter().map(|p| p.milestone.as_str()).collect();
    let want_ms: Vec<&str> = spec.parts.iter().map(|p| p.milestone).collect();
    if reg_ms != want_ms {
        findings.push(SensoriumFinding::new(
            spec.id,
            "milestone-split-mismatch",
            format!("register part milestones {reg_ms:?} != expected {want_ms:?}"),
        ));
    }

    // Check recorded parts against copied-target-text and missing measured values.
    let norm_threshold = row.threshold.as_deref().map(normalize_ws);
    for p in &row.parts {
        if matches!(p.status, Status::Pass | Status::Fail) {
            if p.measured.trim().is_empty() {
                findings.push(SensoriumFinding::new(
                    spec.id,
                    "recorded-without-measured",
                    format!(
                        "part {} has status {} with empty measured value",
                        p.milestone,
                        p.status.as_str()
                    ),
                ));
            } else if let Some(ref nt) = norm_threshold
                && !nt.is_empty()
                && normalize_ws(&p.measured) == *nt
            {
                findings.push(SensoriumFinding::new(
                    spec.id,
                    "pass-copied-threshold",
                    format!(
                        "part {} repeats threshold target text verbatim as measured value",
                        p.milestone
                    ),
                ));
            }
            if p.evidence.is_empty() {
                findings.push(SensoriumFinding::new(
                    spec.id,
                    "recorded-without-receipt",
                    format!(
                        "part {} has status {} with zero receipt evidence",
                        p.milestone,
                        p.status.as_str()
                    ),
                ));
            }
        }
    }

    // Check owner declaration parity.
    if let Some(d) = decl {
        if d.claim.map(claim_kind_to_claim) != Some(spec.claim) {
            findings.push(SensoriumFinding::new(
                spec.id,
                "decl-claim-mismatch",
                format!("declaration claim {:?} != {:?}", d.claim, spec.claim),
            ));
        }
        let decl_ms: Vec<&str> = d
            .milestone_parts
            .iter()
            .map(|m| m.split_once(':').map_or(m.as_str(), |(h, _)| h).trim())
            .collect();
        if decl_ms != want_ms {
            findings.push(SensoriumFinding::new(
                spec.id,
                "decl-milestone-mismatch",
                format!("declaration milestones {decl_ms:?} != expected {want_ms:?}"),
            ));
        }
        if let Some(brief) = row.threshold.as_deref() {
            let missing = missing_brief_numbers(brief, &d.threshold_numbers);
            if !missing.is_empty() {
                findings.push(SensoriumFinding::new(
                    spec.id,
                    "decl-missing-threshold-numbers",
                    format!("declaration threshold_numbers missing brief values: {missing:?}"),
                ));
            }
        }
        if d.chapter
            .criterion
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
        {
            findings.push(SensoriumFinding::new(
                spec.id,
                "decl-missing-criterion",
                "owner declaration missing full threshold criterion text",
            ));
        }
        if let Some(needle) = spec.discrepancy_note_needle {
            let notes = d.chapter.notes.as_deref().unwrap_or("");
            if !notes.contains(needle) {
                findings.push(SensoriumFinding::new(
                    spec.id,
                    "missing-discrepancy-note",
                    format!("declaration notes missing required discrepancy detail `{needle}`"),
                ));
            }
        }
    }
}

const fn claim_kind_to_claim(k: ClaimKind) -> Claim {
    match k {
        ClaimKind::Proof => Claim::Proof,
        ClaimKind::KnownAnswer => Claim::KnownAnswer,
        ClaimKind::Parity => Claim::Parity,
        ClaimKind::Fidelity => Claim::Fidelity,
        ClaimKind::DesignComparison => Claim::DesignComparison,
        ClaimKind::Reality => Claim::Reality,
        ClaimKind::Performance => Claim::Performance,
    }
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches('.')
        .to_ascii_lowercase()
}
