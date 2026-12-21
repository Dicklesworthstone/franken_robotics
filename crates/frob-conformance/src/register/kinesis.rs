#![deny(unsafe_code)]

//! Kinesis chapter gate register audit, consumer-declaration check, and linkage
//! report (`N16c-05`, §16.17, §16.19–§16.24, §40.2, §40.8, §40.9).
//!
//! Covers all 21 Kinesis convergence/parity/fidelity/performance/design-comparison
//! gates (`GATE-KIN-01`..=`GATE-KIN-13` and `GATE-FID-01`..=`GATE-FID-08`) and
//! all 10 Kinesis kill gates (`KILL-DR`, `KILL-RANK`, `KILL-SHADOW`,
//! `KILL-VARIATIONAL`, `KILL-TREEOP`, `KILL-ROWQUEUE`, `KILL-INTERACT`,
//! `KILL-STEPADJOINT`, `KILL-LOOPELIM`, `KILL-ANCESTOR`).
//!
//! Creates no gate or kill record: `registries/gates.toml` (`N40-02`, `N40-10`,
//! `N40-24`, `N40-26`, `N40-27`, `N40-29`) remains the single authoritative store.
//! Owner declarations for all 21 gates and consumer declarations for `KILL-DR`
//! (owned by Chronicle) and `KILL-RANK` (owned by Atelier) live in
//! `crates/frob-dyn/contract.toml` and are read exclusively via
//! `frob_core::contract::read_gate_decls` (`N34x-02`).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr writes (rule L-7).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use frob_core::canon::{CanonError, Canonical, CanonicalBytes, Value as CanonValue, to_canonical};
use frob_core::contract::{ClaimKind, GateDecl, GateRole, read_gate_decls};
use frob_core::testkit::registry::Control;

use crate::control_matrix::parse_tier_spec;
use crate::register::kill::KillMode;
use crate::register::milestones::MilestoneId;
use crate::register::row::{Claim, Status};
use crate::register::validate::{GateRow, Kind, Register};
use crate::register_agreement::missing_brief_numbers;

/// Repository-relative path to Kinesis's crate contract holding the 21 owner
/// declarations and 2 consumer kill-gate declarations (`KILL-DR`, `KILL-RANK`).
pub const KINESIS_CONTRACT_TOML_REL: &str = "crates/frob-dyn/contract.toml";

/// Canonical report schema identifier.
pub const KINESIS_REPORT_SCHEMA: &str = "frob.register.kinesis/1";

/// Ordered list of all 21 Kinesis gate identifiers (`GATE-KIN-01`..=`13`, `GATE-FID-01`..=`08`).
pub const KINESIS_GATE_IDS: [&str; 21] = [
    "GATE-KIN-01",
    "GATE-KIN-02",
    "GATE-KIN-03",
    "GATE-KIN-04",
    "GATE-KIN-05",
    "GATE-KIN-06",
    "GATE-KIN-07",
    "GATE-KIN-08",
    "GATE-KIN-09",
    "GATE-KIN-10",
    "GATE-KIN-11",
    "GATE-KIN-12",
    "GATE-KIN-13",
    "GATE-FID-01",
    "GATE-FID-02",
    "GATE-FID-03",
    "GATE-FID-04",
    "GATE-FID-05",
    "GATE-FID-06",
    "GATE-FID-07",
    "GATE-FID-08",
];

/// The six late-subsection Kinesis gates folded into the main register by `N40-10`.
pub const KINESIS_LATE_GATE_IDS: [&str; 6] = [
    "GATE-KIN-08",
    "GATE-KIN-09",
    "GATE-KIN-10",
    "GATE-KIN-11",
    "GATE-KIN-12",
    "GATE-KIN-13",
];

/// Ordered list of all 10 Kinesis kill-gate identifiers (2 consumer + 8 Kinesis-owned).
pub const KINESIS_KILL_IDS: [&str; 10] = [
    "KILL-DR",
    "KILL-RANK",
    "KILL-SHADOW",
    "KILL-VARIATIONAL",
    "KILL-TREEOP",
    "KILL-ROWQUEUE",
    "KILL-INTERACT",
    "KILL-STEPADJOINT",
    "KILL-LOOPELIM",
    "KILL-ANCESTOR",
];

/// The five late-subsection Kinesis kill gates folded into the main register by `N40-29`.
pub const KINESIS_LATE_KILL_IDS: [&str; 5] = [
    "KILL-ROWQUEUE",
    "KILL-INTERACT",
    "KILL-STEPADJOINT",
    "KILL-LOOPELIM",
    "KILL-ANCESTOR",
];

/// The four late two-claim gates whose single governing claim `N16c-05` confirms.
pub const KINESIS_CONFIRMED_TWO_CLAIM: [(&str, Claim, &str); 4] = [
    ("GATE-KIN-08", Claim::Performance, "KILL-ROWQUEUE"),
    ("GATE-KIN-10", Claim::DesignComparison, "KILL-STEPADJOINT"),
    ("GATE-KIN-11", Claim::Parity, "KILL-LOOPELIM"),
    ("GATE-KIN-12", Claim::Performance, "KILL-ANCESTOR"),
];

/// The two kill gates owned by other chapters (Chronicle, Atelier) where Kinesis is consumer only.
pub const KINESIS_CONSUMER_KILL_IDS: [&str; 2] = ["KILL-DR", "KILL-RANK"];

/// Per-milestone part specification for one Kinesis gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KinesisPartSpec {
    pub milestone: &'static str,
    pub register_scope: &'static str,
}

/// Authoritative chapter-side specification of one Kinesis convergence gate (`N16c-05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KinesisGateSpec {
    pub id: &'static str,
    pub claim: Claim,
    pub section: &'static str,
    pub parts: &'static [KinesisPartSpec],
    pub measured_by: &'static [&'static str],
    pub expected_tiers: &'static [&'static str],
    pub kill_gate: Option<&'static str>,
    pub bet_link: Option<&'static str>,
}

/// Authoritative chapter-side carrier specification of one Kinesis kill gate (`N16c-05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KinesisKillSpec {
    pub id: &'static str,
    pub owner_chapter: &'static str,
    pub kinesis_is_consumer_only: bool,
    pub decided: &'static str,
    pub mode: KillMode,
    pub reread: &'static [&'static str],
    pub carriers: &'static [&'static str],
    pub reads: &'static [&'static str],
}

/// All 21 Kinesis gate specifications (`N16c-05`, §16.17, §16.19–§16.24).
pub const KINESIS_GATE_SPECS: [KinesisGateSpec; 21] = [
    KinesisGateSpec {
        id: "GATE-KIN-01",
        claim: Claim::KnownAnswer,
        section: "16.17",
        parts: &[KinesisPartSpec {
            milestone: "M1",
            register_scope: "",
        }],
        measured_by: &["BD-088"],
        expected_tiers: &["G1:host", "G1:referee"],
        kill_gate: Some("KILL-VARIATIONAL"),
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-KIN-02",
        claim: Claim::Parity,
        section: "16.17",
        parts: &[KinesisPartSpec {
            milestone: "M1",
            register_scope: "",
        }],
        measured_by: &["BD-089"],
        expected_tiers: &["G2:referee"],
        kill_gate: None,
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-KIN-03",
        claim: Claim::Parity,
        section: "16.17",
        parts: &[KinesisPartSpec {
            milestone: "M2",
            register_scope: "",
        }],
        measured_by: &["BD-150", "BD-159"],
        expected_tiers: &["G2:host", "G2:referee"],
        kill_gate: None,
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-KIN-04",
        claim: Claim::KnownAnswer,
        section: "16.17",
        parts: &[
            KinesisPartSpec {
                milestone: "M1",
                register_scope: "referee",
            },
            KinesisPartSpec {
                milestone: "M2",
                register_scope: "`strict`",
            },
        ],
        measured_by: &["N16a-10", "N16c-02", "BD-161", "BD-081", "BD-082", "BD-083"],
        expected_tiers: &["G1:referee", "G4:host"],
        kill_gate: None,
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-KIN-05",
        claim: Claim::KnownAnswer,
        section: "16.17",
        parts: &[KinesisPartSpec {
            milestone: "M2",
            register_scope: "",
        }],
        measured_by: &["BD-181"],
        expected_tiers: &["G5:host", "G5:cuda", "G5:metal"],
        kill_gate: None,
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-KIN-06",
        claim: Claim::Parity,
        section: "16.17",
        parts: &[KinesisPartSpec {
            milestone: "M2",
            register_scope: "",
        }],
        measured_by: &["BD-169", "BD-183"],
        expected_tiers: &["G2:host", "G2:cuda", "G2:metal"],
        kill_gate: None,
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-KIN-07",
        claim: Claim::KnownAnswer,
        section: "16.17",
        parts: &[KinesisPartSpec {
            milestone: "M2",
            register_scope: "",
        }],
        measured_by: &["BD-212", "N16a-15"],
        expected_tiers: &["G1:host", "G4:host"],
        kill_gate: None,
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-KIN-08",
        claim: Claim::Performance,
        section: "16.19",
        parts: &[KinesisPartSpec {
            milestone: "M2",
            register_scope: "",
        }],
        measured_by: &["N16c-16"],
        expected_tiers: &["G5:cuda", "G5:metal"],
        kill_gate: Some("KILL-ROWQUEUE"),
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-KIN-09",
        claim: Claim::KnownAnswer,
        section: "16.20",
        parts: &[KinesisPartSpec {
            milestone: "M8",
            register_scope: "",
        }],
        measured_by: &["N16c-21"],
        expected_tiers: &["G1:host", "G5:host"],
        kill_gate: Some("KILL-INTERACT"),
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-KIN-10",
        claim: Claim::DesignComparison,
        section: "16.21",
        parts: &[KinesisPartSpec {
            milestone: "M6",
            register_scope: "",
        }],
        measured_by: &["N16c-27"],
        expected_tiers: &["G1:host", "G1:cuda"],
        kill_gate: Some("KILL-STEPADJOINT"),
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-KIN-11",
        claim: Claim::Parity,
        section: "16.22",
        parts: &[KinesisPartSpec {
            milestone: "M2",
            register_scope: "",
        }],
        measured_by: &["N16c-33"],
        expected_tiers: &["G1:referee", "G2:referee", "G2:cuda", "G2:metal"],
        kill_gate: Some("KILL-LOOPELIM"),
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-KIN-12",
        claim: Claim::Performance,
        section: "16.23",
        parts: &[KinesisPartSpec {
            milestone: "M2",
            register_scope: "",
        }],
        measured_by: &["N16c-39"],
        expected_tiers: &["G1:host", "G2:host", "G2:cuda", "G2:metal"],
        kill_gate: Some("KILL-ANCESTOR"),
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-KIN-13",
        claim: Claim::KnownAnswer,
        section: "16.24",
        parts: &[KinesisPartSpec {
            milestone: "M2",
            register_scope: "",
        }],
        measured_by: &["N16c-45"],
        expected_tiers: &["G1:host", "G1:cuda", "G1:metal"],
        kill_gate: None,
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-FID-01",
        claim: Claim::Fidelity,
        section: "16.17",
        parts: &[KinesisPartSpec {
            milestone: "M2",
            register_scope: "",
        }],
        measured_by: &["BD-212"],
        expected_tiers: &["G2:host", "G2:referee"],
        kill_gate: None,
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-FID-02",
        claim: Claim::Fidelity,
        section: "16.17",
        parts: &[KinesisPartSpec {
            milestone: "M3",
            register_scope: "",
        }],
        measured_by: &["BD-263"],
        expected_tiers: &["G2:host", "G2:referee"],
        kill_gate: None,
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-FID-03",
        claim: Claim::Fidelity,
        section: "16.17",
        parts: &[KinesisPartSpec {
            milestone: "M2",
            register_scope: "",
        }],
        measured_by: &["BD-213"],
        expected_tiers: &["G1:referee", "G4:referee"],
        kill_gate: None,
        bet_link: Some("BET-34"),
    },
    KinesisGateSpec {
        id: "GATE-FID-04",
        claim: Claim::Fidelity,
        section: "16.17",
        parts: &[KinesisPartSpec {
            milestone: "M3",
            register_scope: "",
        }],
        measured_by: &["BD-265"],
        expected_tiers: &["G2:host", "G2:referee"],
        kill_gate: None,
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-FID-05",
        claim: Claim::KnownAnswer,
        section: "16.17",
        parts: &[KinesisPartSpec {
            milestone: "M3",
            register_scope: "",
        }],
        measured_by: &["BD-266"],
        expected_tiers: &["G1:host", "G1:referee"],
        kill_gate: None,
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-FID-06",
        claim: Claim::KnownAnswer,
        section: "16.17",
        parts: &[KinesisPartSpec {
            milestone: "M2",
            register_scope: "",
        }],
        measured_by: &["BD-208"],
        expected_tiers: &["G1:host", "G1:referee"],
        kill_gate: None,
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-FID-07",
        claim: Claim::Fidelity,
        section: "16.17",
        parts: &[KinesisPartSpec {
            milestone: "M2",
            register_scope: "",
        }],
        measured_by: &["BD-214", "BD-268"],
        expected_tiers: &["G2:referee", "G2:cuda", "G4:referee"],
        kill_gate: Some("KILL-SHADOW"),
        bet_link: None,
    },
    KinesisGateSpec {
        id: "GATE-FID-08",
        claim: Claim::KnownAnswer,
        section: "16.17",
        parts: &[KinesisPartSpec {
            milestone: "M3",
            register_scope: "",
        }],
        measured_by: &["BD-264"],
        expected_tiers: &["G1:host", "G1:referee"],
        kill_gate: None,
        bet_link: None,
    },
];

/// All 10 Kinesis kill-gate specifications (`N16c-05`, §16.17, §16.19–§16.23, `N40-24`/`26`/`27`/`29`).
pub const KINESIS_KILL_SPECS: [KinesisKillSpec; 10] = [
    KinesisKillSpec {
        id: "KILL-DR",
        owner_chapter: "Chronicle",
        kinesis_is_consumer_only: true,
        decided: "M3",
        mode: KillMode::Exit,
        reread: &[],
        carriers: &["BD-264"],
        reads: &["GATE-CHRON-09"],
    },
    KinesisKillSpec {
        id: "KILL-RANK",
        owner_chapter: "Atelier",
        kinesis_is_consumer_only: true,
        decided: "M4",
        mode: KillMode::Exit,
        reread: &[],
        carriers: &["BD-265", "BD-328"],
        reads: &["GATE-ATEL-07"],
    },
    KinesisKillSpec {
        id: "KILL-SHADOW",
        owner_chapter: "Kinesis",
        kinesis_is_consumer_only: false,
        decided: "M3",
        mode: KillMode::Exit,
        reread: &[],
        carriers: &["BD-268"],
        reads: &["GATE-FID-07"],
    },
    KinesisKillSpec {
        id: "KILL-VARIATIONAL",
        owner_chapter: "Kinesis",
        kinesis_is_consumer_only: false,
        decided: "M5",
        mode: KillMode::Exit,
        reread: &[],
        carriers: &["BD-384"],
        reads: &["PILOT-KIN-07", "GATE-KIN-01"],
    },
    KinesisKillSpec {
        id: "KILL-TREEOP",
        owner_chapter: "Kinesis",
        kinesis_is_consumer_only: false,
        decided: "M5",
        mode: KillMode::Exit,
        reread: &[],
        carriers: &["BD-385"],
        reads: &[],
    },
    KinesisKillSpec {
        id: "KILL-ROWQUEUE",
        owner_chapter: "Kinesis",
        kinesis_is_consumer_only: false,
        decided: "M2",
        mode: KillMode::PilotBeforeFunding,
        reread: &[],
        carriers: &["N16cp3-01", "N16c-17"],
        reads: &["PILOT-KIN-13", "GATE-KIN-08"],
    },
    KinesisKillSpec {
        id: "KILL-INTERACT",
        owner_chapter: "Kinesis",
        kinesis_is_consumer_only: false,
        decided: "M8",
        mode: KillMode::Exit,
        reread: &[],
        carriers: &["N16cp2-91", "N16c-22"],
        reads: &["GATE-KIN-09"],
    },
    KinesisKillSpec {
        id: "KILL-STEPADJOINT",
        owner_chapter: "Kinesis",
        kinesis_is_consumer_only: false,
        decided: "M6",
        mode: KillMode::PilotBeforeFunding,
        reread: &[],
        carriers: &["N16cp2-01", "N16c-28"],
        reads: &["PILOT-KIN-14", "GATE-KIN-10"],
    },
    KinesisKillSpec {
        id: "KILL-LOOPELIM",
        owner_chapter: "Kinesis",
        kinesis_is_consumer_only: false,
        decided: "M2",
        mode: KillMode::PilotBeforeFunding,
        reread: &["M3"],
        carriers: &["N16cp3-02", "N16c-34", "N16cp4-01"],
        reads: &["PILOT-KIN-10", "GATE-KIN-11"],
    },
    KinesisKillSpec {
        id: "KILL-ANCESTOR",
        owner_chapter: "Kinesis",
        kinesis_is_consumer_only: false,
        decided: "M2",
        mode: KillMode::PilotBeforeFunding,
        reread: &[],
        carriers: &["N16cp3-03", "N16c-40"],
        reads: &["PILOT-KIN-11", "GATE-KIN-12", "KILL-TREEOP"],
    },
];

/// Single audit finding reported by [`check_kinesis_gates`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KinesisFinding {
    pub id: String,
    pub code: String,
    pub detail: String,
}

impl KinesisFinding {
    #[must_use]
    pub fn new(id: impl Into<String>, code: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            code: code.into(),
            detail: detail.into(),
        }
    }
}

/// Summary status of one Kinesis gate or kill row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KinesisRowStatus {
    pub id: String,
    pub is_kill: bool,
    pub claim: String,
    pub milestone: String,
    pub status: String,
    pub control_count: usize,
    pub tiers: Vec<String>,
    pub carriers: Vec<String>,
}

/// Complete Kinesis gate-register audit report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KinesisGatesReport {
    pub gates_checked: usize,
    pub kills_checked: usize,
    pub consumer_kills_checked: usize,
    pub rows: Vec<KinesisRowStatus>,
    pub findings: Vec<KinesisFinding>,
}

impl KinesisGatesReport {
    #[must_use]
    pub fn ok(&self) -> bool {
        self.findings.is_empty()
    }

    pub fn canonical_bytes(&self) -> Result<CanonicalBytes, CanonError> {
        to_canonical(self)
    }
}

impl Canonical for KinesisGatesReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.int53(
                "consumer_kills_checked",
                i64::try_from(self.consumer_kills_checked).unwrap_or(0),
            )?;
            o.int53(
                "finding_count",
                i64::try_from(self.findings.len()).unwrap_or(0),
            )?;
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
            o.int53(
                "gates_checked",
                i64::try_from(self.gates_checked).unwrap_or(0),
            )?;
            o.int53(
                "kills_checked",
                i64::try_from(self.kills_checked).unwrap_or(0),
            )?;
            o.bool("ok", self.ok())?;
            o.array("rows", |a| {
                for r in &self.rows {
                    a.push_object(|ro| {
                        ro.array("carriers", |ca| {
                            for c in &r.carriers {
                                ca.push_str(c);
                            }
                            Ok(())
                        })?;
                        ro.str("claim", &r.claim)?;
                        ro.int53("control_count", i64::try_from(r.control_count).unwrap_or(0))?;
                        ro.str("id", &r.id)?;
                        ro.bool("is_kill", r.is_kill)?;
                        ro.str("milestone", &r.milestone)?;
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
            o.str("schema", KINESIS_REPORT_SCHEMA)?;
            Ok(())
        })
    }
}

/// Load `[[gate]]` declarations from `crates/frob-dyn/contract.toml` strictly via
/// `frob_core::contract::read_gate_decls`.
pub fn load_kinesis_declarations(root: &Path) -> Result<Vec<GateDecl>, String> {
    let path = root.join(KINESIS_CONTRACT_TOML_REL);
    read_gate_decls(&path).map_err(|e| format!("read {}: {e}", path.display()))
}

fn claim_matches_kind(claim: Claim, kind: ClaimKind) -> bool {
    claim.as_str() == kind.as_str()
}

fn check_row_pass_integrity(row: &GateRow, findings: &mut Vec<KinesisFinding>) {
    for (pidx, p) in row.parts.iter().enumerate() {
        if p.status == Status::Pass {
            if row.controls.is_empty() {
                findings.push(KinesisFinding::new(
                    &row.id,
                    "pass-without-control",
                    format!(
                        "{} part[{pidx}] has status=pass with empty controls",
                        row.id
                    ),
                ));
            }
            if p.measured.trim().is_empty() {
                findings.push(KinesisFinding::new(
                    &row.id,
                    "pass-without-measured",
                    format!(
                        "{} part[{pidx}] has status=pass with empty measured value",
                        row.id
                    ),
                ));
            }
            if p.receipt.trim().is_empty() && p.evidence.is_empty() {
                findings.push(KinesisFinding::new(
                    &row.id,
                    "pass-without-receipt",
                    format!(
                        "{} part[{pidx}] has status=pass with no receipt or evidence",
                        row.id
                    ),
                ));
            }
            let sess = p.recorded.session.trim();
            let impl_by = p.recorded.implemented_by.trim();
            if !sess.is_empty() && sess == impl_by {
                findings.push(KinesisFinding::new(
                    &row.id,
                    "self-certified",
                    format!(
                        "{} part[{pidx}] recorded.session `{sess}` equals recorded.implemented_by",
                        row.id
                    ),
                ));
            }
        }
    }
}

/// Run all `N16c-05` linkage invariants across the 21 Kinesis gates and 10 Kinesis kill gates.
#[must_use]
pub fn check_kinesis_gates(
    reg: &Register,
    kinesis_decls: &[GateDecl],
    all_kill_decls: &[GateDecl],
    controls: &[Control],
    known_beads: Option<&BTreeSet<String>>,
    current_exit: MilestoneId,
) -> KinesisGatesReport {
    let mut findings = Vec::new();
    let mut rows = Vec::with_capacity(KINESIS_GATE_SPECS.len() + KINESIS_KILL_SPECS.len());

    // Reverse control index from controls.toml: gate_id -> set of NC ids.
    let mut reg_controls_by_gate: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for ctrl in controls {
        for gid in &ctrl.gate {
            reg_controls_by_gate
                .entry(gid.as_str())
                .or_default()
                .insert(ctrl.id.as_str());
        }
    }

    // Index Kinesis crate declarations by id and role.
    let mut owner_decls_by_id: BTreeMap<&str, Vec<&GateDecl>> = BTreeMap::new();
    let mut consumer_decls_by_id: BTreeMap<&str, Vec<&GateDecl>> = BTreeMap::new();
    for d in kinesis_decls {
        match d.role {
            GateRole::Owner => owner_decls_by_id.entry(d.id.as_str()).or_default().push(d),
            GateRole::Consumer => consumer_decls_by_id
                .entry(d.id.as_str())
                .or_default()
                .push(d),
        }
    }

    // Index workspace-wide kill owner declarations.
    let mut kill_owners_by_id: BTreeMap<&str, Vec<&GateDecl>> = BTreeMap::new();
    for d in all_kill_decls {
        if d.role == GateRole::Owner && d.is_kill {
            kill_owners_by_id.entry(d.id.as_str()).or_default().push(d);
        }
    }

    let confirmed_two_claim: BTreeSet<&str> = KINESIS_CONFIRMED_TWO_CLAIM
        .iter()
        .map(|&(id, _, _)| id)
        .collect();

    // 1. Audit all 21 Kinesis convergence gates.
    for spec in &KINESIS_GATE_SPECS {
        let Some(row) = reg.get(spec.id) else {
            findings.push(KinesisFinding::new(
                spec.id,
                "missing-gate-row",
                format!("{} absent from registries/gates.toml", spec.id),
            ));
            continue;
        };

        if row.kind != Some(Kind::Convergence) {
            findings.push(KinesisFinding::new(
                spec.id,
                "wrong-kind",
                format!(
                    "{} expected kind=convergence, found {:?}",
                    spec.id, row.kind
                ),
            ));
        }

        if row.claim != Some(spec.claim) {
            findings.push(KinesisFinding::new(
                spec.id,
                "claim-mismatch",
                format!(
                    "{} claim {:?} != expected {}",
                    spec.id,
                    row.claim,
                    spec.claim.as_str()
                ),
            ));
        }

        if row.section != spec.section {
            findings.push(KinesisFinding::new(
                spec.id,
                "section-mismatch",
                format!(
                    "{} section `{}` != expected `{}`",
                    spec.id, row.section, spec.section
                ),
            ));
        }

        // Check parts match spec milestones and scopes.
        let reg_part_ms: Vec<&str> = row.parts.iter().map(|p| p.milestone.as_str()).collect();
        let spec_part_ms: Vec<&str> = spec.parts.iter().map(|p| p.milestone).collect();
        if reg_part_ms != spec_part_ms {
            findings.push(KinesisFinding::new(
                spec.id,
                "milestone-parts-mismatch",
                format!(
                    "{} part milestones {reg_part_ms:?} != expected {spec_part_ms:?}",
                    spec.id
                ),
            ));
        }
        for (pidx, (rp, sp)) in row.parts.iter().zip(spec.parts.iter()).enumerate() {
            let reg_scope = rp.scope.as_deref().unwrap_or("");
            if !sp.register_scope.is_empty() && reg_scope != sp.register_scope {
                findings.push(KinesisFinding::new(
                    spec.id,
                    "part-scope-mismatch",
                    format!(
                        "{} part[{pidx}] scope `{reg_scope}` != expected `{}`",
                        spec.id, sp.register_scope
                    ),
                ));
            }
            if confirmed_two_claim.contains(spec.id) && rp.status == Status::Blocked {
                findings.push(KinesisFinding::new(
                    spec.id,
                    "claim-reading-still-blocked",
                    format!(
                        "{} part[{pidx}] must not remain `blocked` after N16c-05 claim confirmation",
                        spec.id
                    ),
                ));
            }
        }

        // Controls must be non-empty and match controls.toml bidirectionally.
        let row_ctrls: BTreeSet<&str> = row.controls.iter().map(String::as_str).collect();
        let reg_ctrls: BTreeSet<&str> = reg_controls_by_gate
            .get(spec.id)
            .cloned()
            .unwrap_or_default();
        if row_ctrls.is_empty() {
            findings.push(KinesisFinding::new(
                spec.id,
                "missing-controls",
                format!("{} has empty controls in registries/gates.toml", spec.id),
            ));
        }
        if row_ctrls != reg_ctrls {
            findings.push(KinesisFinding::new(
                spec.id,
                "controls-mismatch",
                format!(
                    "{} controls {row_ctrls:?} != controls.toml {reg_ctrls:?}",
                    spec.id
                ),
            ));
        }

        // Tiers must be concrete, valid, and include every expected tier.
        if row.tier.is_empty() || row.tier.iter().any(|t| t == "unassigned") {
            findings.push(KinesisFinding::new(
                spec.id,
                "unassigned-tier",
                format!(
                    "{} must assign concrete tiers (got {:?})",
                    spec.id, row.tier
                ),
            ));
        } else {
            for tok in &row.tier {
                if parse_tier_spec(tok).is_none() {
                    findings.push(KinesisFinding::new(
                        spec.id,
                        "invalid-tier-spec",
                        format!("{} has invalid tier spec `{tok}`", spec.id),
                    ));
                }
            }
            for &exp_t in spec.expected_tiers {
                if !row.tier.iter().any(|t| t == exp_t) {
                    findings.push(KinesisFinding::new(
                        spec.id,
                        "missing-expected-tier",
                        format!("{} missing expected tier `{exp_t}`", spec.id),
                    ));
                }
            }
        }

        // Pass integrity checks.
        check_row_pass_integrity(row, &mut findings);

        // Exactly one owner declaration in crates/frob-dyn/contract.toml.
        let decls = owner_decls_by_id
            .get(spec.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if decls.len() != 1 {
            findings.push(KinesisFinding::new(
                spec.id,
                "owner-declaration-count",
                format!(
                    "{} expected 1 owner declaration in {}, found {}",
                    spec.id,
                    KINESIS_CONTRACT_TOML_REL,
                    decls.len()
                ),
            ));
        } else {
            let decl = decls[0];
            if decl
                .claim
                .is_none_or(|ck| !claim_matches_kind(spec.claim, ck))
            {
                findings.push(KinesisFinding::new(
                    spec.id,
                    "decl-claim-mismatch",
                    format!(
                        "{} declaration claim {:?} != register {}",
                        spec.id,
                        decl.claim,
                        spec.claim.as_str()
                    ),
                ));
            }
            let decl_ms: Vec<&str> = decl
                .milestone_parts
                .iter()
                .filter_map(|mp| mp.split_once(':').map(|(m, _)| m.trim()))
                .collect();
            if decl_ms != spec_part_ms {
                findings.push(KinesisFinding::new(
                    spec.id,
                    "decl-milestones-mismatch",
                    format!(
                        "{} declaration milestones {decl_ms:?} != register {spec_part_ms:?}",
                        spec.id
                    ),
                ));
            }
            if decl
                .chapter
                .criterion
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                findings.push(KinesisFinding::new(
                    spec.id,
                    "decl-missing-criterion",
                    format!("{} owner declaration missing prose `criterion`", spec.id),
                ));
            }
            if decl.chapter.criteria.is_empty() {
                findings.push(KinesisFinding::new(
                    spec.id,
                    "decl-missing-criteria",
                    format!(
                        "{} owner declaration missing machine-readable `criteria[]`",
                        spec.id
                    ),
                ));
            } else {
                for (ci, clause) in decl.chapter.criteria.iter().enumerate() {
                    if clause.unit.trim().is_empty() || clause.value.trim().is_empty() {
                        findings.push(KinesisFinding::new(
                            spec.id,
                            "decl-criterion-incomplete",
                            format!("{} criteria[{ci}] missing unit or value", spec.id),
                        ));
                    }
                }
            }
            if let Some(brief) = row.threshold.as_deref() {
                let missing_nums = missing_brief_numbers(brief, &decl.threshold_numbers);
                if !missing_nums.is_empty() {
                    findings.push(KinesisFinding::new(
                        spec.id,
                        "decl-missing-brief-numbers",
                        format!(
                            "{} declaration threshold_numbers missing register brief numbers: {:?}",
                            spec.id, missing_nums
                        ),
                    ));
                }
            }
            if let Some(exp_kill) = spec.kill_gate
                && decl.chapter.kill.as_deref() != Some(exp_kill)
            {
                findings.push(KinesisFinding::new(
                    spec.id,
                    "decl-kill-mismatch",
                    format!(
                        "{} declaration kill {:?} != expected `{exp_kill}`",
                        spec.id, decl.chapter.kill
                    ),
                ));
            }
            if let Some(exp_bet) = spec.bet_link
                && decl.chapter.bet.as_deref() != Some(exp_bet)
            {
                findings.push(KinesisFinding::new(
                    spec.id,
                    "decl-bet-mismatch",
                    format!(
                        "{} declaration bet {:?} != expected `{exp_bet}`",
                        spec.id, decl.chapter.bet
                    ),
                ));
            }
            for &carrier in spec.measured_by {
                if !decl.chapter.measured_by.iter().any(|m| m == carrier) {
                    findings.push(KinesisFinding::new(
                        spec.id,
                        "decl-missing-carrier",
                        format!("{} declaration measured_by missing `{carrier}`", spec.id),
                    ));
                }
            }
            if confirmed_two_claim.contains(spec.id) {
                let notes = decl.chapter.notes.as_deref().unwrap_or("");
                if !notes.contains("Owner claim confirmation") {
                    findings.push(KinesisFinding::new(
                        spec.id,
                        "decl-missing-claim-confirmation-note",
                        format!(
                            "{} confirmed two-claim declaration must record governing clause in `notes`",
                            spec.id
                        ),
                    ));
                }
            }
        }

        // Carrier bead existence in bead graph when loaded.
        if let Some(beads) = known_beads {
            for &carrier in spec.measured_by {
                if !beads.contains(carrier) {
                    findings.push(KinesisFinding::new(
                        spec.id,
                        "unknown-carrier-bead",
                        format!(
                            "{} carrier bead `{carrier}` absent from bead graph",
                            spec.id
                        ),
                    ));
                }
            }
        }

        let status_str = row
            .parts
            .first()
            .map_or_else(|| "not-run".to_owned(), |p| p.status.as_str().to_owned());
        rows.push(KinesisRowStatus {
            id: spec.id.to_owned(),
            is_kill: false,
            claim: spec.claim.as_str().to_owned(),
            milestone: row.milestone.clone().unwrap_or_else(|| {
                spec.parts
                    .first()
                    .map_or_else(String::new, |p| p.milestone.to_owned())
            }),
            status: status_str,
            control_count: row.controls.len(),
            tiers: row.tier.clone(),
            carriers: spec.measured_by.iter().map(|s| (*s).to_owned()).collect(),
        });
    }

    // 2. Audit all 10 Kinesis kill gates (8 Kinesis-owned + 2 consumer-only).
    let mut consumer_kills_checked = 0usize;
    for kspec in &KINESIS_KILL_SPECS {
        let Some(row) = reg.get(kspec.id) else {
            findings.push(KinesisFinding::new(
                kspec.id,
                "missing-kill-row",
                format!("{} absent from registries/gates.toml", kspec.id),
            ));
            continue;
        };

        if row.kind != Some(Kind::Kill) {
            findings.push(KinesisFinding::new(
                kspec.id,
                "wrong-kind",
                format!("{} expected kind=kill, found {:?}", kspec.id, row.kind),
            ));
        }

        if row
            .kill
            .trigger
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            findings.push(KinesisFinding::new(
                kspec.id,
                "missing-kill-trigger",
                format!("{} missing kill trigger", kspec.id),
            ));
        }
        if row
            .kill
            .fallback
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            findings.push(KinesisFinding::new(
                kspec.id,
                "missing-kill-fallback",
                format!("{} missing kill fallback", kspec.id),
            ));
        }
        if row.kill.decided.as_deref() != Some(kspec.decided) {
            findings.push(KinesisFinding::new(
                kspec.id,
                "kill-decided-mismatch",
                format!(
                    "{} decided {:?} != expected {}",
                    kspec.id, row.kill.decided, kspec.decided
                ),
            ));
        }
        if row.kill.mode != kspec.mode {
            findings.push(KinesisFinding::new(
                kspec.id,
                "kill-mode-mismatch",
                format!(
                    "{} mode {:?} != expected {:?}",
                    kspec.id, row.kill.mode, kspec.mode
                ),
            ));
        }
        for &r in kspec.reads {
            if !row.kill.reads.iter().any(|x| x == r) {
                findings.push(KinesisFinding::new(
                    kspec.id,
                    "kill-missing-read",
                    format!("{} reads {:?} missing `{r}`", kspec.id, row.kill.reads),
                ));
            }
        }
        for &rr in kspec.reread {
            if !row.kill.reread.iter().any(|x| x == rr) {
                findings.push(KinesisFinding::new(
                    kspec.id,
                    "kill-missing-reread",
                    format!("{} reread {:?} missing `{rr}`", kspec.id, row.kill.reread),
                ));
            }
        }

        // Workspace-wide kill owner declaration uniqueness (never >1 owner; required once decided exit passed).
        let ws_owners = kill_owners_by_id
            .get(kspec.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if ws_owners.len() > 1 {
            findings.push(KinesisFinding::new(
                kspec.id,
                "duplicate-kill-owner",
                format!(
                    "{} has {} owner declarations across workspace contracts (max 1)",
                    kspec.id,
                    ws_owners.len()
                ),
            ));
        }
        if let Some(dec_ms) = MilestoneId::parse(kspec.decided)
            && current_exit > dec_ms
            && ws_owners.is_empty()
        {
            findings.push(KinesisFinding::new(
                kspec.id,
                "past-due-kill-missing-owner",
                format!(
                    "{} decided at {} is past {} without an owner declaration",
                    kspec.id,
                    kspec.decided,
                    current_exit.as_str()
                ),
            ));
        }

        // Kinesis-side consumer-only check for KILL-DR and KILL-RANK.
        let kin_owners = owner_decls_by_id
            .get(kspec.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let kin_consumers = consumer_decls_by_id
            .get(kspec.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if kspec.kinesis_is_consumer_only {
            consumer_kills_checked += 1;
            if !kin_owners.is_empty() {
                findings.push(KinesisFinding::new(
                    kspec.id,
                    "consumer-kill-declared-owner",
                    format!(
                        "{} is owned by {}; {} must not carry role=\"owner\"",
                        kspec.id, kspec.owner_chapter, KINESIS_CONTRACT_TOML_REL
                    ),
                ));
            }
            if kin_consumers.len() != 1 {
                findings.push(KinesisFinding::new(
                    kspec.id,
                    "missing-consumer-kill-decl",
                    format!(
                        "{} expected 1 role=\"consumer\" declaration in {}, found {}",
                        kspec.id,
                        KINESIS_CONTRACT_TOML_REL,
                        kin_consumers.len()
                    ),
                ));
            } else {
                let cdecl = kin_consumers[0];
                let notes = cdecl.chapter.notes.as_deref().unwrap_or("");
                if !notes.contains("Governing register reading")
                    || !notes.contains("Chapter reading")
                {
                    findings.push(KinesisFinding::new(
                        kspec.id,
                        "consumer-kill-missing-both-readings",
                        format!(
                            "{} consumer declaration notes must record both Chapter and Governing register readings",
                            kspec.id
                        ),
                    ));
                }
                if cdecl.trigger.as_deref() != row.kill.trigger.as_deref() {
                    findings.push(KinesisFinding::new(
                        kspec.id,
                        "consumer-kill-trigger-diverges",
                        format!(
                            "{} consumer declaration trigger must restate the governing register trigger",
                            kspec.id
                        ),
                    ));
                }
                if cdecl.fallback.as_deref() != row.kill.fallback.as_deref() {
                    findings.push(KinesisFinding::new(
                        kspec.id,
                        "consumer-kill-fallback-diverges",
                        format!(
                            "{} consumer declaration fallback must restate the governing register fallback",
                            kspec.id
                        ),
                    ));
                }
            }
        } else if !kin_owners.is_empty() {
            // N16c-05 writes no kill owner declarations; carriers write them at decision time.
            // (Allowed once a deciding carrier bead writes it, but never duplicated.)
            if kin_owners.len() > 1 {
                findings.push(KinesisFinding::new(
                    kspec.id,
                    "duplicate-kill-owner-in-frob-dyn",
                    format!("{} has multiple owner declarations in frob-dyn", kspec.id),
                ));
            }
        }

        // Carrier bead existence.
        if let Some(beads) = known_beads {
            for &carrier in kspec.carriers {
                if !beads.contains(carrier) {
                    findings.push(KinesisFinding::new(
                        kspec.id,
                        "unknown-carrier-bead",
                        format!(
                            "{} carrier bead `{carrier}` absent from bead graph",
                            kspec.id
                        ),
                    ));
                }
            }
        }

        rows.push(KinesisRowStatus {
            id: kspec.id.to_owned(),
            is_kill: true,
            claim: "kill".to_owned(),
            milestone: kspec.decided.to_owned(),
            status: "not-fired".to_owned(),
            control_count: 0,
            tiers: Vec::new(),
            carriers: kspec.carriers.iter().map(|s| (*s).to_owned()).collect(),
        });
    }

    KinesisGatesReport {
        gates_checked: KINESIS_GATE_SPECS.len(),
        kills_checked: KINESIS_KILL_SPECS.len(),
        consumer_kills_checked,
        rows,
        findings,
    }
}
