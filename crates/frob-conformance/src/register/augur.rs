#![deny(unsafe_code)]

//! Augur chapter gate register audit, linkage checks, and late-subsection pointer table
//! (`N25d-41`, §25.27, §40.1, §40.3, §40.4, §38.13).
//!
//! Covers the 24 convergence/proof/parity/performance/design-comparison gates
//! (`GATE-AUGUR-01`..=`GATE-AUGUR-24`) and 18 kill gates (`KILL-AUGUR-*` and
//! `KILL-SYNTH-*`) of §25.27, plus the pointer table for the 11 later-subsection
//! gates (`GATE-AUGUR-25`..=`GATE-AUGUR-35`, `N40-10`) and 4 later-subsection
//! kill gates (`KILL-COUPLING`, `KILL-AUGUR-BRACKET`, `KILL-SYNTH-REGRESSOR`,
//! `KILL-WEAKVAR`, `N40-29`), making all 35 gates and 22 kill gates traceable
//! from one place.
//!
//! Creates no gate or kill record: `registries/gates.toml` (`N40-02`, `N40-10`,
//! `N40-26`, `N40-29`) remains the single authoritative store. Owner `[[gate]]`
//! declarations are read strictly via `frob_core::contract::read_gate_decls`.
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
use crate::register::row::{Claim, Status, parse_milestone_ord};
use crate::register::validate::{GateRow, Kind, Register};
use crate::register_agreement::missing_brief_numbers;
use crate::tiers::Tier;

/// Repository-relative path to Augur's crate contract holding the 24 owner declarations.
pub const AUGUR_CONTRACT_TOML_REL: &str = "crates/frob-mission/contract.toml";

/// Canonical report schema identifier.
pub const AUGUR_REPORT_SCHEMA: &str = "frob.register.augur/1";

/// Ordered list of the 24 §25.27 Augur gates (`GATE-AUGUR-01`..=`GATE-AUGUR-24`).
pub const AUGUR_GATE_IDS: [&str; 24] = [
    "GATE-AUGUR-01",
    "GATE-AUGUR-02",
    "GATE-AUGUR-03",
    "GATE-AUGUR-04",
    "GATE-AUGUR-05",
    "GATE-AUGUR-06",
    "GATE-AUGUR-07",
    "GATE-AUGUR-08",
    "GATE-AUGUR-09",
    "GATE-AUGUR-10",
    "GATE-AUGUR-11",
    "GATE-AUGUR-12",
    "GATE-AUGUR-13",
    "GATE-AUGUR-14",
    "GATE-AUGUR-15",
    "GATE-AUGUR-16",
    "GATE-AUGUR-17",
    "GATE-AUGUR-18",
    "GATE-AUGUR-19",
    "GATE-AUGUR-20",
    "GATE-AUGUR-21",
    "GATE-AUGUR-22",
    "GATE-AUGUR-23",
    "GATE-AUGUR-24",
];

/// Ordered list of the 18 §25.27 Augur kill gates (`N40-26`).
pub const AUGUR_KILL_IDS: [&str; 18] = [
    "KILL-AUGUR-TIE",
    "KILL-AUGUR-FALSECERT",
    "KILL-AUGUR-REGION",
    "KILL-AUGUR-CUTS",
    "KILL-AUGUR-REUSE",
    "KILL-AUGUR-SEPARATE",
    "KILL-AUGUR-ALIAS",
    "KILL-AUGUR-PROBE",
    "KILL-AUGUR-DOMINANCE",
    "KILL-AUGUR-LABELS",
    "KILL-AUGUR-TRANSPORT",
    "KILL-AUGUR-FACILITY",
    "KILL-AUGUR-PHASE",
    "KILL-AUGUR-SYMEVENT",
    "KILL-SYNTH-CODESIGN",
    "KILL-SYNTH-TRAJOPT",
    "KILL-SYNTH-LINKAGE",
    "KILL-SYNTH-CONT",
];

/// The five carrier-table gates whose `tier` maps strictly to `g1_known_answers`
/// (`N25d-41` plus round-4 note S-15 adding `GATE-AUGUR-08`).
pub const AUGUR_CARRIER_G1_GATES: [&str; 5] = [
    "GATE-AUGUR-08",
    "GATE-AUGUR-17",
    "GATE-AUGUR-18",
    "GATE-AUGUR-21",
    "GATE-AUGUR-22",
];

/// Per-milestone part specification with its single recording bead (`N25d-41`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AugurPartSpec {
    pub milestone: &'static str,
    pub register_scope: &'static str,
    pub recorded_by: &'static str,
}

/// Authoritative chapter-side specification of one §25.27 Augur gate (`N25d-41`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AugurGateSpec {
    pub id: &'static str,
    pub claim: Claim,
    pub section: &'static str,
    pub parts: &'static [AugurPartSpec],
    pub carriers: &'static [&'static str],
    pub expected_tiers: &'static [&'static str],
    pub carrier_tier_g1_only: bool,
    pub strata_fixture_needle: Option<&'static str>,
    pub reconciliation_note_needle: Option<&'static str>,
}

/// Authoritative chapter-side specification of one §25.27 Augur kill gate (`N25d-41`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AugurKillSpec {
    pub id: &'static str,
    pub decided: &'static str,
    pub mode: KillMode,
    pub deciding_bead: &'static str,
    pub carriers: &'static [&'static str],
    pub reads: &'static [&'static str],
}

/// Pointer entry for a later-subsection Augur gate (`GATE-AUGUR-25`..=`35`) or kill gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AugurLatePointer {
    pub id: &'static str,
    pub is_kill: bool,
    pub register_owner: &'static str,
    pub chapter_owner_range: &'static str,
}

/// All 24 §25.27 Augur gate specifications (`N25d-41`).
pub const AUGUR_GATE_SPECS: [AugurGateSpec; 24] = [
    AugurGateSpec {
        id: "GATE-AUGUR-01",
        claim: Claim::KnownAnswer,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M1",
            register_scope: "",
            recorded_by: "BD-136",
        }],
        carriers: &["BD-136"],
        expected_tiers: &["G1:host", "G1:auditor", "G2:host"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-02",
        claim: Claim::KnownAnswer,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M1",
            register_scope: "",
            recorded_by: "N25a-21",
        }],
        carriers: &["BD-130", "N25a-21"],
        expected_tiers: &["G1:host", "G1:auditor"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: Some("stance"),
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-03",
        claim: Claim::KnownAnswer,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M1",
            register_scope: "",
            recorded_by: "N25c-22",
        }],
        carriers: &["BD-129", "N25c-20", "N25c-21", "N25c-22"],
        expected_tiers: &["G1:host", "G1:auditor"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: Some("docking"),
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-04",
        claim: Claim::KnownAnswer,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M1",
            register_scope: "",
            recorded_by: "N25a-22",
        }],
        carriers: &["BD-131", "N25a-22"],
        expected_tiers: &["G1:host", "G2:host"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-05",
        claim: Claim::Proof,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M1",
            register_scope: "",
            recorded_by: "N25b-06",
        }],
        carriers: &["BD-133", "N25b-06"],
        expected_tiers: &["G1:host", "G1:auditor", "G5:host"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-06",
        claim: Claim::Proof,
        section: "25.27",
        parts: &[
            AugurPartSpec {
                milestone: "M1",
                register_scope: "",
                recorded_by: "BD-136",
            },
            AugurPartSpec {
                milestone: "M3",
                register_scope: "repeated",
                recorded_by: "BD-294",
            },
        ],
        carriers: &["BD-136", "BD-294"],
        expected_tiers: &["G0:host", "G4:host"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-07",
        claim: Claim::DesignComparison,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M1",
            register_scope: "",
            recorded_by: "BD-140",
        }],
        carriers: &["BD-140"],
        expected_tiers: &["G1:host"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: None,
        reconciliation_note_needle: Some("design-comparison"),
    },
    AugurGateSpec {
        id: "GATE-AUGUR-08",
        claim: Claim::KnownAnswer,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M3",
            register_scope: "",
            recorded_by: "N25a-25",
        }],
        carriers: &["BD-288", "N25a-25"],
        expected_tiers: &["G1:host"],
        carrier_tier_g1_only: true,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-09",
        claim: Claim::KnownAnswer,
        section: "25.27",
        parts: &[
            AugurPartSpec {
                milestone: "M3",
                register_scope: "pilot: PILOT-C-32",
                recorded_by: "",
            },
            AugurPartSpec {
                milestone: "M4",
                register_scope: "",
                recorded_by: "N25b-11",
            },
        ],
        carriers: &["BD-289", "BD-358", "N25b-11"],
        expected_tiers: &["G1:host"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: None,
        reconciliation_note_needle: Some("PILOT-C-32"),
    },
    AugurGateSpec {
        id: "GATE-AUGUR-10",
        claim: Claim::KnownAnswer,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M3",
            register_scope: "",
            recorded_by: "BD-290",
        }],
        carriers: &["BD-290"],
        expected_tiers: &["G1:host", "G1:auditor"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: Some("alias"),
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-11",
        claim: Claim::DesignComparison,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M4",
            register_scope: "",
            recorded_by: "N28c-16",
        }],
        carriers: &["BD-291", "N28c-16"],
        expected_tiers: &["G1:host"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-12",
        claim: Claim::KnownAnswer,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M3",
            register_scope: "",
            recorded_by: "N25a-26",
        }],
        carriers: &["BD-292", "N25a-26"],
        expected_tiers: &["G1:host"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-13",
        claim: Claim::DesignComparison,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M3",
            register_scope: "",
            recorded_by: "BD-293",
        }],
        carriers: &["BD-293"],
        expected_tiers: &["G0:host", "G1:referee"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-14",
        claim: Claim::Performance,
        section: "25.27",
        parts: &[
            AugurPartSpec {
                milestone: "M3",
                register_scope: "",
                recorded_by: "N25ax-02",
            },
            AugurPartSpec {
                milestone: "M4",
                register_scope: "",
                recorded_by: "N25a-27",
            },
        ],
        carriers: &["BD-354", "N25d-30", "N25ax-02", "N25a-27"],
        expected_tiers: &["G0:host", "G1:host"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-15",
        claim: Claim::Parity,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M4",
            register_scope: "",
            recorded_by: "N25a-28",
        }],
        carriers: &["BD-355", "N25a-28"],
        expected_tiers: &["G1:host", "G1:auditor", "G2:host", "G2:cuda", "G2:metal"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-16",
        claim: Claim::DesignComparison,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M4",
            register_scope: "",
            recorded_by: "N25c-26",
        }],
        carriers: &["BD-359", "N25c-26"],
        expected_tiers: &["G0:auditor", "G1:host", "G1:auditor", "G1:referee"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-17",
        claim: Claim::KnownAnswer,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M4",
            register_scope: "",
            recorded_by: "N25d-19",
        }],
        carriers: &["BD-360", "N25d-10", "BD-361", "N25d-19"],
        expected_tiers: &["G1:host", "G1:auditor", "G1:referee"],
        carrier_tier_g1_only: true,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-18",
        claim: Claim::DesignComparison,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M4",
            register_scope: "",
            recorded_by: "N25d-14",
        }],
        carriers: &["BD-362", "N25d-14"],
        expected_tiers: &["G1:host", "G1:referee"],
        carrier_tier_g1_only: true,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-19",
        claim: Claim::KnownAnswer,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M4",
            register_scope: "",
            recorded_by: "N25c-38",
        }],
        carriers: &["BD-363", "N25c-38"],
        expected_tiers: &["G1:host", "G5:host", "G5:cuda", "G5:metal"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-20",
        claim: Claim::KnownAnswer,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M6",
            register_scope: "",
            recorded_by: "N25c-45",
        }],
        carriers: &["BD-425", "N25c-45"],
        expected_tiers: &["G1:host", "G1:referee"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-21",
        claim: Claim::KnownAnswer,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M6",
            register_scope: "",
            recorded_by: "N25d-03",
        }],
        carriers: &["BD-426", "N25d-03"],
        expected_tiers: &["G1:host", "G1:referee"],
        carrier_tier_g1_only: true,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-22",
        claim: Claim::KnownAnswer,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M8",
            register_scope: "",
            recorded_by: "N25d-24",
        }],
        carriers: &["BD-437", "N25d-24"],
        expected_tiers: &["G1:host"],
        carrier_tier_g1_only: true,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-23",
        claim: Claim::DesignComparison,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M8",
            register_scope: "",
            recorded_by: "N25c-04",
        }],
        carriers: &["N25c-02", "N25c-04"],
        expected_tiers: &["G1:host", "G1:referee"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
    AugurGateSpec {
        id: "GATE-AUGUR-24",
        claim: Claim::DesignComparison,
        section: "25.27",
        parts: &[AugurPartSpec {
            milestone: "M8",
            register_scope: "",
            recorded_by: "N25c-34",
        }],
        carriers: &["BD-435", "N25c-34"],
        expected_tiers: &["G1:host", "G1:referee"],
        carrier_tier_g1_only: false,
        strata_fixture_needle: None,
        reconciliation_note_needle: None,
    },
];

/// All 18 §25.27 Augur kill-gate carrier mappings (`N25d-41`, `N40-26`).
pub const AUGUR_KILL_SPECS: [AugurKillSpec; 18] = [
    AugurKillSpec {
        id: "KILL-AUGUR-TIE",
        decided: "M3",
        mode: KillMode::Exit,
        deciding_bead: "N25a-18",
        carriers: &["N25a-18", "BD-317", "N25c-20", "N25d-27", "N25d-45"],
        reads: &[
            "PILOT-MISSION-01",
            "PILOT-INFOGAME-01",
            "GATE-AUGUR-02",
            "GATE-AUGUR-03",
            "GATE-AUGUR-04",
        ],
    },
    AugurKillSpec {
        id: "KILL-AUGUR-FALSECERT",
        decided: "M1",
        mode: KillMode::Standing,
        deciding_bead: "N25b-04",
        carriers: &["N25b-04", "BD-133", "BD-136", "BD-316"],
        reads: &[
            "PILOT-CERT-01",
            "GATE-AUGUR-01",
            "GATE-AUGUR-05",
            "GATE-AUGUR-06",
        ],
    },
    AugurKillSpec {
        id: "KILL-AUGUR-REGION",
        decided: "M3",
        mode: KillMode::Exit,
        deciding_bead: "BD-289",
        carriers: &["BD-289"],
        reads: &["PILOT-C-32", "GATE-AUGUR-09"],
    },
    AugurKillSpec {
        id: "KILL-AUGUR-CUTS",
        decided: "M4",
        mode: KillMode::Exit,
        deciding_bead: "N25b-17",
        carriers: &["N25b-17", "BD-357"],
        reads: &["PILOT-CUTS-01", "PILOT-QUOTIENT-01"],
    },
    AugurKillSpec {
        id: "KILL-AUGUR-REUSE",
        decided: "M3",
        mode: KillMode::Standing,
        deciding_bead: "N25a-19",
        carriers: &["N25a-19", "BD-292", "N25d-29"],
        reads: &["PILOT-REVALIDATE-01", "GATE-AUGUR-12"],
    },
    AugurKillSpec {
        id: "KILL-AUGUR-SEPARATE",
        decided: "M3",
        mode: KillMode::Exit,
        deciding_bead: "N25b-26",
        carriers: &["N25b-26", "BD-293"],
        reads: &["PILOT-SEPARATE-01", "GATE-AUGUR-13"],
    },
    AugurKillSpec {
        id: "KILL-AUGUR-ALIAS",
        decided: "M3",
        mode: KillMode::Exit,
        deciding_bead: "N25b-29",
        carriers: &["N25b-29", "BD-290"],
        reads: &["PILOT-ALIAS-01", "GATE-AUGUR-10"],
    },
    AugurKillSpec {
        id: "KILL-AUGUR-PROBE",
        decided: "M3",
        mode: KillMode::Exit,
        deciding_bead: "N25c-16",
        carriers: &["N25c-16", "BD-291", "N25e-41"],
        reads: &["PILOT-PROBE-01", "GATE-AUGUR-11", "GATE-AUGUR-34"],
    },
    AugurKillSpec {
        id: "KILL-AUGUR-DOMINANCE",
        decided: "M4",
        mode: KillMode::Exit,
        deciding_bead: "N25c-27",
        carriers: &["N25c-27", "BD-359"],
        reads: &["PILOT-C-40", "GATE-AUGUR-16"],
    },
    AugurKillSpec {
        id: "KILL-AUGUR-LABELS",
        decided: "M4",
        mode: KillMode::Exit,
        deciding_bead: "N25c-40",
        carriers: &["N25c-40", "BD-363"],
        reads: &["PILOT-LABELSET-01", "PILOT-LABELS-01", "GATE-AUGUR-19"],
    },
    AugurKillSpec {
        id: "KILL-AUGUR-TRANSPORT",
        decided: "M8",
        mode: KillMode::Exit,
        deciding_bead: "N25c-05",
        carriers: &["N25c-05", "N25c-01"],
        reads: &["PILOT-TRANSPORT-01", "PILOT-TRANSPORT-02", "GATE-AUGUR-23"],
    },
    AugurKillSpec {
        id: "KILL-AUGUR-FACILITY",
        decided: "M8",
        mode: KillMode::Exit,
        deciding_bead: "N25c-35",
        carriers: &["N25c-35", "N25c-28"],
        reads: &["PILOT-FACILITY-01", "GATE-AUGUR-24"],
    },
    AugurKillSpec {
        id: "KILL-AUGUR-PHASE",
        decided: "M6",
        mode: KillMode::Exit,
        deciding_bead: "N25c-46",
        carriers: &["N25c-46", "N25c-42"],
        reads: &["PILOT-PHASE-01", "PILOT-PHASE-02", "GATE-AUGUR-20"],
    },
    AugurKillSpec {
        id: "KILL-AUGUR-SYMEVENT",
        decided: "M6",
        mode: KillMode::Exit,
        deciding_bead: "N25d-05",
        carriers: &["N25d-05"],
        reads: &["PILOT-SYMEVENT-01", "PILOT-SYMEVENT-02", "GATE-AUGUR-21"],
    },
    AugurKillSpec {
        id: "KILL-SYNTH-CODESIGN",
        decided: "M4",
        mode: KillMode::Exit,
        deciding_bead: "N25d-11",
        carriers: &["N25d-11"],
        reads: &["PILOT-CODESIGN-01", "GATE-AUGUR-17"],
    },
    AugurKillSpec {
        id: "KILL-SYNTH-TRAJOPT",
        decided: "M4",
        mode: KillMode::Exit,
        deciding_bead: "N25d-15",
        carriers: &["N25d-15"],
        reads: &["PILOT-TRAJOPT-01", "GATE-AUGUR-18"],
    },
    AugurKillSpec {
        id: "KILL-SYNTH-LINKAGE",
        decided: "M4",
        mode: KillMode::Exit,
        deciding_bead: "N25d-20",
        carriers: &["N25d-20"],
        reads: &["PILOT-C-34", "GATE-AUGUR-17"],
    },
    AugurKillSpec {
        id: "KILL-SYNTH-CONT",
        decided: "M8",
        mode: KillMode::Exit,
        deciding_bead: "N25d-25",
        carriers: &["N25d-25"],
        reads: &["PILOT-C-34-cont", "GATE-AUGUR-22"],
    },
];

/// Pointer table for the 11 later-subsection Augur gates (`GATE-AUGUR-25`..=`35`, `N40-10`)
/// and 4 later-subsection kill gates (`N40-29`), making all 35 gates and 22 kill gates
/// traceable from one place (`N25d-41` Acceptance Criterion 5).
pub const AUGUR_LATE_POINTERS: [AugurLatePointer; 15] = [
    AugurLatePointer {
        id: "GATE-AUGUR-25",
        is_kill: false,
        register_owner: "N40-10",
        chapter_owner_range: "N25e-01..N25e-44",
    },
    AugurLatePointer {
        id: "GATE-AUGUR-26",
        is_kill: false,
        register_owner: "N40-10",
        chapter_owner_range: "N25e-01..N25e-44",
    },
    AugurLatePointer {
        id: "GATE-AUGUR-27",
        is_kill: false,
        register_owner: "N40-10",
        chapter_owner_range: "N25e-01..N25e-44",
    },
    AugurLatePointer {
        id: "GATE-AUGUR-28",
        is_kill: false,
        register_owner: "N40-10",
        chapter_owner_range: "N25e-16",
    },
    AugurLatePointer {
        id: "GATE-AUGUR-29",
        is_kill: false,
        register_owner: "N40-10",
        chapter_owner_range: "N25e-21",
    },
    AugurLatePointer {
        id: "GATE-AUGUR-30",
        is_kill: false,
        register_owner: "N40-10",
        chapter_owner_range: "N25e-25",
    },
    AugurLatePointer {
        id: "GATE-AUGUR-31",
        is_kill: false,
        register_owner: "N40-10",
        chapter_owner_range: "N25e-01..N25e-44",
    },
    AugurLatePointer {
        id: "GATE-AUGUR-32",
        is_kill: false,
        register_owner: "N40-10",
        chapter_owner_range: "N25e-01..N25e-44",
    },
    AugurLatePointer {
        id: "GATE-AUGUR-33",
        is_kill: false,
        register_owner: "N40-10",
        chapter_owner_range: "N25e-01..N25e-44",
    },
    AugurLatePointer {
        id: "GATE-AUGUR-34",
        is_kill: false,
        register_owner: "N40-10",
        chapter_owner_range: "N25e-01..N25e-44",
    },
    AugurLatePointer {
        id: "GATE-AUGUR-35",
        is_kill: false,
        register_owner: "N40-10",
        chapter_owner_range: "N25e-01..N25e-44",
    },
    AugurLatePointer {
        id: "KILL-COUPLING",
        is_kill: true,
        register_owner: "N40-29",
        chapter_owner_range: "N25e-01..N25e-44",
    },
    AugurLatePointer {
        id: "KILL-AUGUR-BRACKET",
        is_kill: true,
        register_owner: "N40-29",
        chapter_owner_range: "N25e-16",
    },
    AugurLatePointer {
        id: "KILL-SYNTH-REGRESSOR",
        is_kill: true,
        register_owner: "N40-29",
        chapter_owner_range: "N25e-21",
    },
    AugurLatePointer {
        id: "KILL-WEAKVAR",
        is_kill: true,
        register_owner: "N40-29",
        chapter_owner_range: "N25e-25",
    },
];

/// Single audit finding reported by [`check_augur_gates`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AugurFinding {
    pub id: String,
    pub code: String,
    pub detail: String,
}

impl AugurFinding {
    #[must_use]
    pub fn new(id: impl Into<String>, code: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            code: code.into(),
            detail: detail.into(),
        }
    }
}

/// Summary status of one Augur gate or kill row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AugurRowStatus {
    pub id: String,
    pub is_kill: bool,
    pub claim: String,
    pub milestone: String,
    pub status: String,
    pub control_count: usize,
    pub tiers: Vec<String>,
    pub carriers: Vec<String>,
}

/// Complete Augur gate-register audit report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AugurGatesReport {
    pub gates_checked: usize,
    pub kills_checked: usize,
    pub late_pointers_checked: usize,
    pub rows: Vec<AugurRowStatus>,
    pub findings: Vec<AugurFinding>,
}

impl AugurGatesReport {
    #[must_use]
    pub fn ok(&self) -> bool {
        self.findings.is_empty()
    }

    pub fn canonical_bytes(&self) -> Result<CanonicalBytes, CanonError> {
        to_canonical(self)
    }
}

impl Canonical for AugurGatesReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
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
            o.int53(
                "late_pointers_checked",
                i64::try_from(self.late_pointers_checked).unwrap_or(0),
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
            o.str("schema", AUGUR_REPORT_SCHEMA)?;
            Ok(())
        })
    }
}

/// Load `[[gate]]` declarations from `crates/frob-mission/contract.toml` strictly via
/// `frob_core::contract::read_gate_decls`.
pub fn load_augur_declarations(root: &Path) -> Result<Vec<GateDecl>, String> {
    let path = root.join(AUGUR_CONTRACT_TOML_REL);
    read_gate_decls(&path).map_err(|e| format!("read {}: {e}", path.display()))
}

/// Run all nine `N25d-41` linkage invariants plus the 15-entry late-subsection pointer check.
///
/// `all_kill_decls` carries every `KILL-*` `[[gate]]` declaration collected across workspace
/// crate contracts (`crates/*/contract.toml`), allowing part (6) to verify that no kill gate
/// has >1 owner declaration at any time and that any kill gate whose `decided` exit has passed
/// (`current_exit > decided`) carries an owner declaration.
#[must_use]
pub fn check_augur_gates(
    reg: &Register,
    owner_decls: &[GateDecl],
    all_kill_decls: &[GateDecl],
    controls: &[Control],
    known_beads: Option<&BTreeSet<String>>,
    current_exit: MilestoneId,
) -> AugurGatesReport {
    let mut findings = Vec::new();
    let mut rows = Vec::with_capacity(AUGUR_GATE_SPECS.len() + AUGUR_KILL_SPECS.len());

    // Build reverse map from controls.toml: gate_id -> set of NC ids naming that gate.
    let mut reg_controls_by_gate: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for ctrl in controls {
        for gid in &ctrl.gate {
            reg_controls_by_gate
                .entry(gid.as_str())
                .or_default()
                .insert(ctrl.id.as_str());
        }
    }

    // Index owner declarations by gate id.
    let mut decls_by_id: BTreeMap<&str, Vec<&GateDecl>> = BTreeMap::new();
    for d in owner_decls {
        if d.role == GateRole::Owner {
            decls_by_id.entry(d.id.as_str()).or_default().push(d);
        }
    }

    let mut kill_owners_by_id: BTreeMap<&str, Vec<&GateDecl>> = BTreeMap::new();
    for d in all_kill_decls {
        if d.role == GateRole::Owner && d.is_kill {
            kill_owners_by_id.entry(d.id.as_str()).or_default().push(d);
        }
    }

    // Audit all 24 §25.27 convergence gates.
    for spec in &AUGUR_GATE_SPECS {
        let matching: Vec<&GateRow> = reg.gates.iter().filter(|g| g.id == spec.id).collect();
        if matching.is_empty() {
            findings.push(AugurFinding::new(
                spec.id,
                "missing-row",
                "Augur gate missing from registries/gates.toml",
            ));
            continue;
        }
        if matching.len() > 1 {
            findings.push(AugurFinding::new(
                spec.id,
                "duplicate-id",
                format!("expected 1 record, found {}", matching.len()),
            ));
        }
        let row = matching[0];
        if row.is_kill() {
            findings.push(AugurFinding::new(
                spec.id,
                "wrong-kind",
                "convergence gate has kind = kill",
            ));
        }

        // Part 2: valid claim from the seven, matching the register.
        if row.claim != Some(spec.claim) {
            findings.push(AugurFinding::new(
                spec.id,
                "claim-mismatch",
                format!(
                    "register claim {:?} != expected {:?}",
                    row.claim, spec.claim
                ),
            ));
        }

        // Part 3: exactly one owner declaration whose claim, milestone_parts, threshold_numbers,
        // criterion, measured_by, reconciliation notes, and strata_fixture agree.
        let owners = decls_by_id.get(spec.id).map(Vec::as_slice).unwrap_or(&[]);
        if owners.is_empty() {
            findings.push(AugurFinding::new(
                spec.id,
                "missing-owner-decl",
                "missing owner [[gate]] declaration in crates/frob-mission/contract.toml",
            ));
        } else if owners.len() > 1 {
            findings.push(AugurFinding::new(
                spec.id,
                "duplicate-owner-decl",
                format!("expected 1 owner declaration, found {}", owners.len()),
            ));
        } else {
            audit_gate_declaration(spec, row, owners[0], &mut findings);
        }

        // Part 4 & Part 7: check parts (no pass without controls, no self-certified pass,
        // and verify parts match spec milestones/scopes).
        let want_ms: Vec<&str> = spec.parts.iter().map(|p| p.milestone).collect();
        let live_ms: Vec<&str> = row.parts.iter().map(|p| p.milestone.as_str()).collect();
        if live_ms != want_ms {
            findings.push(AugurFinding::new(
                spec.id,
                "milestone-parts-mismatch",
                format!("register parts {live_ms:?} != expected {want_ms:?}"),
            ));
        }
        for p in &row.parts {
            if p.status == Status::Pass {
                if row.controls.is_empty() {
                    findings.push(AugurFinding::new(
                        spec.id,
                        "pass-without-control",
                        format!("part {} records pass with empty controls", p.milestone),
                    ));
                }
                let sess = p.recorded.session.trim();
                let impl_by = p.recorded.implemented_by.trim();
                if !sess.is_empty() && sess == impl_by {
                    findings.push(AugurFinding::new(
                        spec.id,
                        "self-certified",
                        format!(
                            "part {} recording session `{sess}` equals implemented_by",
                            p.milestone
                        ),
                    ));
                }
            }
        }

        // Part 5: carrier beads exist in bead graph when known_beads provided.
        if let Some(beads) = known_beads {
            for carrier in spec.carriers {
                if !beads.contains(*carrier) {
                    findings.push(AugurFinding::new(
                        spec.id,
                        "unknown-carrier-bead",
                        format!("carrier bead `{carrier}` not found in bead graph"),
                    ));
                }
            }
        }

        // Part 8: bidirectional controls match against controls.toml.
        let live_ctrls: BTreeSet<&str> = row.controls.iter().map(String::as_str).collect();
        let expected_ctrls: BTreeSet<&str> = reg_controls_by_gate
            .get(spec.id)
            .cloned()
            .unwrap_or_default();
        for nc_id in &expected_ctrls {
            if !live_ctrls.contains(*nc_id) {
                findings.push(AugurFinding::new(
                    spec.id,
                    "missing-registered-control",
                    format!(
                        "controls.toml control `{nc_id}` names `{}` but is absent from gate controls",
                        spec.id
                    ),
                ));
            }
        }
        for nc_id in &live_ctrls {
            if !expected_ctrls.contains(*nc_id) {
                findings.push(AugurFinding::new(
                    spec.id,
                    "dangling-gate-control",
                    format!(
                        "gate `{}` lists `{nc_id}` which is missing or omits `{}` in controls.toml",
                        spec.id, spec.id
                    ),
                ));
            }
        }

        // Part 9: tier filled, non-unassigned, parseable; carrier-table gates map strictly to
        // `g1_known_answers`.
        if row.tier.is_empty() || row.tier.iter().any(|t| t == "unassigned") {
            findings.push(AugurFinding::new(
                spec.id,
                "unassigned-tier",
                format!(
                    "gate `{}` has empty or unassigned tier {:?}",
                    spec.id, row.tier
                ),
            ));
        } else {
            for t in &row.tier {
                match parse_tier_spec(t) {
                    None => findings.push(AugurFinding::new(
                        spec.id,
                        "invalid-tier-spec",
                        format!("gate `{}` has invalid tier token `{t}`", spec.id),
                    )),
                    Some((parsed_tier, _)) => {
                        if spec.carrier_tier_g1_only && parsed_tier != Tier::G1KnownAnswers {
                            findings.push(AugurFinding::new(
                                spec.id,
                                "carrier-tier-not-g1",
                                format!(
                                    "carrier-table gate `{}` tier `{t}` maps to `{}`, expected `g1_known_answers`",
                                    spec.id,
                                    parsed_tier.target_name()
                                ),
                            ));
                        }
                    }
                }
            }
        }

        rows.push(AugurRowStatus {
            id: spec.id.to_owned(),
            is_kill: false,
            claim: row
                .claim
                .map_or_else(|| "missing".to_owned(), |c| c.as_str().to_owned()),
            milestone: row.milestone.clone().unwrap_or_default(),
            status: row.derived_status().as_str().to_owned(),
            control_count: row.controls.len(),
            tiers: row.tier.clone(),
            carriers: spec.carriers.iter().map(|s| (*s).to_owned()).collect(),
        });
    }

    // Audit all 18 §25.27 kill gates (Parts 1, 5, 6).
    let curr_ord = parse_milestone_ord(current_exit.as_str()).unwrap_or(1);
    for kspec in &AUGUR_KILL_SPECS {
        let matching: Vec<&GateRow> = reg.gates.iter().filter(|g| g.id == kspec.id).collect();
        if matching.is_empty() {
            findings.push(AugurFinding::new(
                kspec.id,
                "missing-kill-row",
                "Augur kill gate missing from registries/gates.toml",
            ));
            continue;
        }
        if matching.len() > 1 {
            findings.push(AugurFinding::new(
                kspec.id,
                "duplicate-id",
                format!("expected 1 kill record, found {}", matching.len()),
            ));
        }
        let row = matching[0];
        if row.effective_kind() != Kind::Kill {
            findings.push(AugurFinding::new(
                kspec.id,
                "wrong-kind",
                "kill gate record does not have kind = kill",
            ));
        }
        if row
            .kill
            .trigger
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
        {
            findings.push(AugurFinding::new(
                kspec.id,
                "kill-missing-trigger",
                "kill gate missing trigger text",
            ));
        }
        if row
            .kill
            .fallback
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
        {
            findings.push(AugurFinding::new(
                kspec.id,
                "kill-missing-fallback",
                "kill gate missing fallback text",
            ));
        }
        let decided_ms = row.kill.decided.as_deref().unwrap_or("");
        if decided_ms != kspec.decided {
            findings.push(AugurFinding::new(
                kspec.id,
                "kill-decided-mismatch",
                format!(
                    "kill decided `{decided_ms}` != expected `{}`",
                    kspec.decided
                ),
            ));
        }
        if row.kill.mode != kspec.mode {
            findings.push(AugurFinding::new(
                kspec.id,
                "kill-mode-mismatch",
                format!(
                    "kill mode `{}` != expected `{}`",
                    row.kill.mode.as_str(),
                    kspec.mode.as_str()
                ),
            ));
        }
        if kspec.deciding_bead.trim().is_empty() {
            findings.push(AugurFinding::new(
                kspec.id,
                "kill-missing-decider",
                "kill carrier map missing deciding bead",
            ));
        }
        if let Some(beads) = known_beads {
            for carrier in kspec.carriers {
                if !beads.contains(*carrier) {
                    findings.push(AugurFinding::new(
                        kspec.id,
                        "unknown-carrier-bead",
                        format!("kill carrier bead `{carrier}` not found in bead graph"),
                    ));
                }
            }
        }

        // Part 6: at most one owner declaration at any time; exactly one once exit > decided.
        let kill_owners = kill_owners_by_id
            .get(kspec.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if kill_owners.len() > 1 {
            findings.push(AugurFinding::new(
                kspec.id,
                "duplicate-kill-owner",
                format!(
                    "kill gate `{}` has {} owner declarations (max 1)",
                    kspec.id,
                    kill_owners.len()
                ),
            ));
        }
        if let Some(dec_ord) = parse_milestone_ord(kspec.decided)
            && curr_ord > dec_ord
            && kill_owners.is_empty()
        {
            findings.push(AugurFinding::new(
                kspec.id,
                "missing-kill-owner-past-due",
                format!(
                    "kill gate `{}` (decided at {}) has no owner declaration after exit {}",
                    kspec.id,
                    kspec.decided,
                    current_exit.as_str()
                ),
            ));
        }

        rows.push(AugurRowStatus {
            id: kspec.id.to_owned(),
            is_kill: true,
            claim: "kill".to_owned(),
            milestone: decided_ms.to_owned(),
            status: "not-fired".to_owned(),
            control_count: 0,
            tiers: Vec::new(),
            carriers: kspec.carriers.iter().map(|s| (*s).to_owned()).collect(),
        });
    }

    // Trace all 15 later-subsection pointers (`GATE-AUGUR-25..=35` + 4 late kill gates).
    for ptr in &AUGUR_LATE_POINTERS {
        let count = reg.gates.iter().filter(|g| g.id == ptr.id).count();
        if count != 1 {
            findings.push(AugurFinding::new(
                ptr.id,
                "late-pointer-missing",
                format!(
                    "later-subsection pointer `{}` (register owner {}) expected 1 record in gates.toml, found {count}",
                    ptr.id, ptr.register_owner
                ),
            ));
        }
    }

    AugurGatesReport {
        gates_checked: AUGUR_GATE_SPECS.len(),
        kills_checked: AUGUR_KILL_SPECS.len(),
        late_pointers_checked: AUGUR_LATE_POINTERS.len(),
        rows,
        findings,
    }
}

fn audit_gate_declaration(
    spec: &AugurGateSpec,
    row: &GateRow,
    decl: &GateDecl,
    findings: &mut Vec<AugurFinding>,
) {
    if decl.claim.map(claim_kind_to_claim) != Some(spec.claim) {
        findings.push(AugurFinding::new(
            spec.id,
            "decl-claim-mismatch",
            format!("declaration claim {:?} != {:?}", decl.claim, spec.claim),
        ));
    }
    let want_ms: Vec<&str> = spec.parts.iter().map(|p| p.milestone).collect();
    let decl_ms: Vec<&str> = decl
        .milestone_parts
        .iter()
        .map(|m| m.split_once(':').map_or(m.as_str(), |(h, _)| h).trim())
        .collect();
    if decl_ms != want_ms {
        findings.push(AugurFinding::new(
            spec.id,
            "decl-milestone-mismatch",
            format!("declaration milestones {decl_ms:?} != expected {want_ms:?}"),
        ));
    }
    if let Some(brief) = row.threshold.as_deref() {
        let missing = missing_brief_numbers(brief, &decl.threshold_numbers);
        if !missing.is_empty() {
            findings.push(AugurFinding::new(
                spec.id,
                "decl-missing-threshold-numbers",
                format!("declaration threshold_numbers missing brief values: {missing:?}"),
            ));
        }
    }
    if decl
        .chapter
        .criterion
        .as_deref()
        .is_none_or(|s| s.trim().is_empty())
    {
        findings.push(AugurFinding::new(
            spec.id,
            "decl-missing-criterion",
            "owner declaration missing full threshold criterion",
        ));
    }
    for part in spec.parts {
        if part.recorded_by.is_empty() {
            continue;
        }
        if !decl
            .chapter
            .measured_by
            .iter()
            .any(|b| b == part.recorded_by)
        {
            findings.push(AugurFinding::new(
                spec.id,
                "decl-missing-recorder",
                format!(
                    "owner declaration measured_by omits recorder `{}` for part {}",
                    part.recorded_by, part.milestone
                ),
            ));
        }
    }
    if let Some(needle) = spec.reconciliation_note_needle {
        let notes = decl.chapter.notes.as_deref().unwrap_or("");
        if !notes.contains(needle) {
            findings.push(AugurFinding::new(
                spec.id,
                "missing-reconciliation-note",
                format!("declaration notes missing reconciliation detail `{needle}`"),
            ));
        }
    }
    if let Some(needle) = spec.strata_fixture_needle {
        let sf = decl.chapter.strata_fixture.as_deref().unwrap_or("");
        if !sf.to_ascii_lowercase().contains(needle) {
            findings.push(AugurFinding::new(
                spec.id,
                "missing-strata-fixture",
                format!("declaration strata_fixture missing `{needle}`"),
            ));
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
