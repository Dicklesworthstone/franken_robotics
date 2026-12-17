#![allow(dead_code)]

//! Constructions counterexample catalogue checks and G0 host binding (`N10-CX`, `CX-019..=CX-097`,
//! `GATE-GAUNT-01`, Appendix N.1, N.7, N.35, §38.1, §38.11).
//!
//! Determinism class D0; zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use frob_conformance::catalogue;
use frob_conformance::counterexamples::{
    CxValidationOptions, SeedFindings, cx_number, is_cx_obligation, validate,
};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::tiers::{
    Budget, Entry, FilterExtension, FilterResolution, Measured, Milestone, Outcome, Site,
    TableError, TierTable,
};
use frob_core::registry::toml::{self as frob_toml, Value as TomlValue};
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, Control, ControlKind, ControlState, Counterexample, Counterexamples,
    PlanCase,
};

/// First and last counterexample numbers of Chapter 10 (Constructions, `N10-CX`).
pub const N10_CX_FIRST: u64 = 19;
pub const N10_CX_LAST: u64 = 97;
pub const N10_CX_COUNT: usize = 79;

/// Committed 5-column printout path reproducing columns 1..=5 of the N10-CX table cell for cell.
pub const TABLE_PATH: &str = "docs/gauntlet/cx_constructions.md";

/// Bead graph export used to verify planting beads resolve (`N10-CX` test `cx_planted_by_resolves`).
pub const IDMAP_PATH: &str = "planning/fable/beads/integration/load_state/main/idmap.json";

/// Constructions registry path used to resolve per-construction milestones.
pub const CONSTRUCTIONS_PATH: &str = "crates/frob-conformance/registry/constructions.toml";

/// Expected `case_supplied_by` text on `CX-034` (`N10-CX` §1 and notes).
pub const CX034_SUPPLIER: &str = "§22.9.2 transverse-instability fixture (CX-237)";

/// The five FACT entries in `CX-019..=CX-097` that carry `rerun = false` and seed as obligations.
pub const FACT_IDS: [&str; 5] = ["CX-029", "CX-040", "CX-060", "CX-079", "CX-093"];

/// Per-construction expected counts (39 constructions summing to 79; `C-11` has 0).
/// `CX-035` is counted under `C-10` and also names `C-16`.
pub const PER_CONSTRUCTION_COUNTS: &[(&str, usize)] = &[
    ("C-01", 1),
    ("C-02", 1),
    ("C-03", 2),
    ("C-04", 2),
    ("C-05", 1),
    ("C-06", 1),
    ("C-07", 3),
    ("C-08", 1),
    ("C-09", 3),
    ("C-10", 2),
    ("C-12", 2),
    ("C-13", 1),
    ("C-14", 1),
    ("C-15", 1),
    ("C-16", 3),
    ("C-17", 4),
    ("C-18", 3),
    ("C-19", 4),
    ("C-20", 1),
    ("C-21", 2),
    ("C-22", 2),
    ("C-23", 1),
    ("C-24", 1),
    ("C-25", 1),
    ("C-26", 2),
    ("C-27", 2),
    ("C-28", 2),
    ("C-29", 3),
    ("C-30", 2),
    ("C-31", 3),
    ("C-32", 4),
    ("C-33", 1),
    ("C-34", 2),
    ("C-35", 2),
    ("C-36", 3),
    ("C-37", 1),
    ("C-38", 2),
    ("C-39", 2),
    ("C-40", 4),
];

/// Frozen specification row for one Chapter 10 counterexample (`CX-019..=CX-097`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cx10Spec {
    pub id: &'static str,
    pub construction: &'static str,
    pub kind: ControlKind,
    pub planting_bead: &'static str,
    pub plant_id: &'static str,
    pub is_fact: bool,
    pub direct_gates: &'static [&'static str],
}

/// Complete 79-entry frozen table for `N10-CX` (`CX-019`..=`CX-097`).
pub const SPEC_ROWS: &[Cx10Spec] = &[
    Cx10Spec {
        id: "CX-019",
        construction: "C-01",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-01",
        plant_id: "SPEC-C-01:cx-019",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-020",
        construction: "C-02",
        kind: ControlKind::Mutation,
        planting_bead: "N13-18",
        plant_id: "N13-18:M2",
        is_fact: false,
        direct_gates: &["GATE-MARROW-01", "GATE-MARROW-04"],
    },
    Cx10Spec {
        id: "CX-021",
        construction: "C-03",
        kind: ControlKind::PlantedDesign,
        planting_bead: "SPEC-C-03",
        plant_id: "SPEC-C-03:cx-021",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-022",
        construction: "C-03",
        kind: ControlKind::PlantedDesign,
        planting_bead: "SPEC-C-03",
        plant_id: "SPEC-C-03:cx-022",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-023",
        construction: "C-04",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-04",
        plant_id: "SPEC-C-04:cx-023",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-024",
        construction: "C-04",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-04",
        plant_id: "SPEC-C-04:cx-024",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-025",
        construction: "C-05",
        kind: ControlKind::PlantedInput,
        planting_bead: "SPEC-C-05",
        plant_id: "SPEC-C-05:cx-025",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-026",
        construction: "C-06",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-06",
        plant_id: "SPEC-C-06:cx-026",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-027",
        construction: "C-07",
        kind: ControlKind::PlantedInput,
        planting_bead: "SPEC-C-07",
        plant_id: "SPEC-C-07:cx-027",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-028",
        construction: "C-07",
        kind: ControlKind::PlantedDesign,
        planting_bead: "SPEC-C-07",
        plant_id: "SPEC-C-07:cx-028",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-029",
        construction: "C-07",
        kind: ControlKind::PlantedInput,
        planting_bead: "SPEC-C-07",
        plant_id: "SPEC-C-07:cx-029",
        is_fact: true,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-030",
        construction: "C-08",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-08",
        plant_id: "SPEC-C-08:cx-030",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-031",
        construction: "C-09",
        kind: ControlKind::PlantedDesign,
        planting_bead: "SPEC-C-09",
        plant_id: "SPEC-C-09:cx-031",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-032",
        construction: "C-09",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-09",
        plant_id: "SPEC-C-09:cx-032",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-033",
        construction: "C-09",
        kind: ControlKind::PlantedInput,
        planting_bead: "SPEC-C-09",
        plant_id: "SPEC-C-09:cx-033",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-034",
        construction: "C-10",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-10",
        plant_id: "SPEC-C-10:cx-034",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-035",
        construction: "C-10",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-10",
        plant_id: "SPEC-C-10:cx-035",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-036",
        construction: "C-12",
        kind: ControlKind::PlantedDesign,
        planting_bead: "N10a-11",
        plant_id: "N10a-11:cx-036",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-037",
        construction: "C-12",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-12",
        plant_id: "SPEC-C-12:cx-037",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-038",
        construction: "C-13",
        kind: ControlKind::PlantedInput,
        planting_bead: "SPEC-C-13",
        plant_id: "SPEC-C-13:cx-038",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-039",
        construction: "C-14",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-14",
        plant_id: "SPEC-C-14:cx-039",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-040",
        construction: "C-15",
        kind: ControlKind::PlantedInput,
        planting_bead: "SPEC-C-15",
        plant_id: "SPEC-C-15:cx-040",
        is_fact: true,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-041",
        construction: "C-16",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-16",
        plant_id: "SPEC-C-16:cx-041",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-042",
        construction: "C-16",
        kind: ControlKind::PlantedWorld,
        planting_bead: "N10b-02",
        plant_id: "N10b-02:cx-042",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-043",
        construction: "C-16",
        kind: ControlKind::PlantedInput,
        planting_bead: "N10b-01",
        plant_id: "N10b-01:cx-043",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-044",
        construction: "C-17",
        kind: ControlKind::PlantedDesign,
        planting_bead: "N10b-04",
        plant_id: "N10b-04:cx-044",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-045",
        construction: "C-17",
        kind: ControlKind::PlantedInput,
        planting_bead: "SPEC-C-17",
        plant_id: "SPEC-C-17:cx-045",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-046",
        construction: "C-17",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-17",
        plant_id: "SPEC-C-17:cx-046",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-047",
        construction: "C-17",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-17",
        plant_id: "SPEC-C-17:cx-047",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-048",
        construction: "C-18",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-18",
        plant_id: "SPEC-C-18:cx-048",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-049",
        construction: "C-18",
        kind: ControlKind::PlantedWorld,
        planting_bead: "SPEC-C-18",
        plant_id: "SPEC-C-18:cx-049",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-050",
        construction: "C-18",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-18",
        plant_id: "SPEC-C-18:cx-050",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-051",
        construction: "C-19",
        kind: ControlKind::PlantedDesign,
        planting_bead: "N10b-09",
        plant_id: "N10b-09:cx-051",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-052",
        construction: "C-19",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-19",
        plant_id: "SPEC-C-19:cx-052",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-053",
        construction: "C-19",
        kind: ControlKind::PlantedWorld,
        planting_bead: "SPEC-C-19",
        plant_id: "SPEC-C-19:cx-053",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-054",
        construction: "C-19",
        kind: ControlKind::PlantedDesign,
        planting_bead: "N10b-08",
        plant_id: "N10b-08:cx-054",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-055",
        construction: "C-20",
        kind: ControlKind::PlantedWorld,
        planting_bead: "SPEC-C-20",
        plant_id: "SPEC-C-20:cx-055",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-056",
        construction: "C-21",
        kind: ControlKind::PlantedDesign,
        planting_bead: "SPEC-C-21",
        plant_id: "SPEC-C-21:cx-056",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-057",
        construction: "C-21",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-21",
        plant_id: "SPEC-C-21:cx-057",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-058",
        construction: "C-22",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-22",
        plant_id: "SPEC-C-22:cx-058",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-059",
        construction: "C-22",
        kind: ControlKind::PlantedDesign,
        planting_bead: "N10b-12",
        plant_id: "N10b-12:cx-059",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-060",
        construction: "C-23",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-23",
        plant_id: "SPEC-C-23:cx-060",
        is_fact: true,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-061",
        construction: "C-24",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-24",
        plant_id: "SPEC-C-24:cx-061",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-062",
        construction: "C-25",
        kind: ControlKind::PlantedInput,
        planting_bead: "SPEC-C-25",
        plant_id: "SPEC-C-25:cx-062",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-063",
        construction: "C-26",
        kind: ControlKind::Aa,
        planting_bead: "SPEC-C-26",
        plant_id: "SPEC-C-26:cx-063",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-064",
        construction: "C-26",
        kind: ControlKind::PlantedInput,
        planting_bead: "SPEC-C-26",
        plant_id: "SPEC-C-26:cx-064",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-065",
        construction: "C-27",
        kind: ControlKind::PlantedInput,
        planting_bead: "SPEC-C-27",
        plant_id: "SPEC-C-27:cx-065",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-066",
        construction: "C-27",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-27",
        plant_id: "SPEC-C-27:cx-066",
        is_fact: false,
        direct_gates: &[],
    },
    Cx10Spec {
        id: "CX-067",
        construction: "C-28",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-28",
        plant_id: "SPEC-C-28:monotone_pruning",
        is_fact: false,
        direct_gates: &["GATE-NEMESIS-03"],
    },
    Cx10Spec {
        id: "CX-068",
        construction: "C-28",
        kind: ControlKind::PlantedWorld,
        planting_bead: "SPEC-C-28",
        plant_id: "SPEC-C-28:keep_any_failure",
        is_fact: false,
        direct_gates: &["GATE-NEMESIS-01"],
    },
    Cx10Spec {
        id: "CX-069",
        construction: "C-29",
        kind: ControlKind::Mutation,
        planting_bead: "N10c-01",
        plant_id: "N10c-01:shapley_as_necessity",
        is_fact: false,
        direct_gates: &["GATE-AUTOPSY-04"],
    },
    Cx10Spec {
        id: "CX-070",
        construction: "C-29",
        kind: ControlKind::Mutation,
        planting_bead: "N10c-01",
        plant_id: "N10c-01:no_placebo",
        is_fact: false,
        direct_gates: &["GATE-AUTOPSY-05"],
    },
    Cx10Spec {
        id: "CX-071",
        construction: "C-29",
        kind: ControlKind::PlantedInput,
        planting_bead: "SPEC-C-29",
        plant_id: "SPEC-C-29:snapshot_fork_for_design_parameter",
        is_fact: false,
        direct_gates: &["GATE-AUTOPSY-02", "GATE-AUTOPSY-06"],
    },
    Cx10Spec {
        id: "CX-072",
        construction: "C-30",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-30",
        plant_id: "SPEC-C-30:raw_minimum",
        is_fact: false,
        direct_gates: &["GATE-ARENA-03", "GATE-CORTEX-10"],
    },
    Cx10Spec {
        id: "CX-073",
        construction: "C-30",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-30",
        plant_id: "SPEC-C-30:truncated_minimum",
        is_fact: false,
        direct_gates: &["GATE-ARENA-03"],
    },
    Cx10Spec {
        id: "CX-074",
        construction: "C-31",
        kind: ControlKind::Mutation,
        planting_bead: "N10c-02",
        plant_id: "N10c-02:project_then_clip",
        is_fact: false,
        direct_gates: &["GATE-SHIELD-02"],
    },
    Cx10Spec {
        id: "CX-075",
        construction: "C-31",
        kind: ControlKind::PlantedInput,
        planting_bead: "N10c-02",
        plant_id: "N10c-02:prefix_not_compared",
        is_fact: false,
        direct_gates: &["GATE-SHIELD-02"],
    },
    Cx10Spec {
        id: "CX-076",
        construction: "C-31",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-31",
        plant_id: "SPEC-C-31:omits_gravity_term",
        is_fact: false,
        direct_gates: &["GATE-SHIELD-01"],
    },
    Cx10Spec {
        id: "CX-077",
        construction: "C-32",
        kind: ControlKind::PlantedInput,
        planting_bead: "SPEC-C-32",
        plant_id: "SPEC-C-32:cx-077",
        is_fact: false,
        direct_gates: &["GATE-LEMMA-03"],
    },
    Cx10Spec {
        id: "CX-078",
        construction: "C-32",
        kind: ControlKind::PlantedInput,
        planting_bead: "SPEC-C-32",
        plant_id: "SPEC-C-32:authority_ignored",
        is_fact: false,
        direct_gates: &["GATE-AUGUR-02"],
    },
    Cx10Spec {
        id: "CX-079",
        construction: "C-32",
        kind: ControlKind::PlantedDesign,
        planting_bead: "SPEC-C-32",
        plant_id: "SPEC-C-32:support_polygon_screen",
        is_fact: true,
        direct_gates: &["GATE-AUGUR-02"],
    },
    Cx10Spec {
        id: "CX-080",
        construction: "C-32",
        kind: ControlKind::PlantedInput,
        planting_bead: "N10c-04",
        plant_id: "N10c-04:joint_paving_allowed",
        is_fact: false,
        direct_gates: &["GATE-AUGUR-09"],
    },
    Cx10Spec {
        id: "CX-081",
        construction: "C-33",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-33",
        plant_id: "SPEC-C-33:circumscribed_disc",
        is_fact: false,
        direct_gates: &["GATE-HAB-10"],
    },
    Cx10Spec {
        id: "CX-082",
        construction: "C-34",
        kind: ControlKind::PlantedDesign,
        planting_bead: "SPEC-C-34",
        plant_id: "SPEC-C-34:closure_only",
        is_fact: false,
        direct_gates: &["GATE-AUGUR-17"],
    },
    Cx10Spec {
        id: "CX-083",
        construction: "C-34",
        kind: ControlKind::Mutation,
        planting_bead: "N10c-05",
        plant_id: "N10c-05:complete_from_alpha_alone",
        is_fact: false,
        direct_gates: &["GATE-AUGUR-22"],
    },
    Cx10Spec {
        id: "CX-084",
        construction: "C-35",
        kind: ControlKind::Mutation,
        planting_bead: "N10c-06",
        plant_id: "N10c-06:drops_residue_at_window_end",
        is_fact: false,
        direct_gates: &["GATE-FOUNDRY-03"],
    },
    Cx10Spec {
        id: "CX-085",
        construction: "C-35",
        kind: ControlKind::Mutation,
        planting_bead: "N10c-06",
        plant_id: "N10c-06:drops_rare_cycles",
        is_fact: false,
        direct_gates: &["GATE-FOUNDRY-03"],
    },
    Cx10Spec {
        id: "CX-086",
        construction: "C-36",
        kind: ControlKind::PlantedInput,
        planting_bead: "N10c-08",
        plant_id: "N10c-08:cx-086",
        is_fact: false,
        direct_gates: &["GATE-TRAC-01"],
    },
    Cx10Spec {
        id: "CX-087",
        construction: "C-36",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-36",
        plant_id: "SPEC-C-36:wrong_trivialization",
        is_fact: false,
        direct_gates: &["GATE-KIN-01"],
    },
    Cx10Spec {
        id: "CX-088",
        construction: "C-36",
        kind: ControlKind::Mutation,
        planting_bead: "N10c-08",
        plant_id: "N10c-08:all_wheels_ideal",
        is_fact: false,
        direct_gates: &["GATE-TRAC-01"],
    },
    Cx10Spec {
        id: "CX-089",
        construction: "C-37",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-37",
        plant_id: "SPEC-C-37:independent_rows",
        is_fact: false,
        direct_gates: &["GATE-TRAC-04"],
    },
    Cx10Spec {
        id: "CX-090",
        construction: "C-38",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-38",
        plant_id: "SPEC-C-38:heat_double_counted",
        is_fact: false,
        direct_gates: &["GATE-SINEW-02"],
    },
    Cx10Spec {
        id: "CX-091",
        construction: "C-38",
        kind: ControlKind::PlantedInput,
        planting_bead: "SPEC-C-38",
        plant_id: "SPEC-C-38:cx-091",
        is_fact: false,
        direct_gates: &["GATE-SINEW-08"],
    },
    Cx10Spec {
        id: "CX-092",
        construction: "C-39",
        kind: ControlKind::PlantedInput,
        planting_bead: "N10c-09",
        plant_id: "N10c-09:richer_curve_fit",
        is_fact: false,
        direct_gates: &["GATE-AUGUR-11"],
    },
    Cx10Spec {
        id: "CX-093",
        construction: "C-39",
        kind: ControlKind::PlantedWorld,
        planting_bead: "N10c-09",
        plant_id: "N10c-09:unconditional_certificate",
        is_fact: true,
        direct_gates: &["GATE-AUGUR-11"],
    },
    Cx10Spec {
        id: "CX-094",
        construction: "C-40",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-40",
        plant_id: "SPEC-C-40:separate_enclosures",
        is_fact: false,
        direct_gates: &["GATE-AUGUR-16"],
    },
    Cx10Spec {
        id: "CX-095",
        construction: "C-40",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-40",
        plant_id: "SPEC-C-40:marginal_coverage_only",
        is_fact: false,
        direct_gates: &["GATE-AUGUR-16"],
    },
    Cx10Spec {
        id: "CX-096",
        construction: "C-40",
        kind: ControlKind::Mutation,
        planting_bead: "SPEC-C-40",
        plant_id: "SPEC-C-40:tick_indexed_field",
        is_fact: false,
        direct_gates: &["GATE-AUGUR-16"],
    },
    Cx10Spec {
        id: "CX-097",
        construction: "C-40",
        kind: ControlKind::PlantedInput,
        planting_bead: "SPEC-C-40",
        plant_id: "SPEC-C-40:paired_verdict_only",
        is_fact: false,
        direct_gates: &["GATE-AUGUR-16"],
    },
];

/// Returns `true` when `defined_in` places an entry under Chapter 10 (Constructions, `C-01..=C-40`
/// or `§10`).
#[must_use]
pub fn is_chapter10_defined_in(defined_in: &str) -> bool {
    let t = defined_in.trim();
    if t.starts_with("§10") {
        return true;
    }
    if let Some(rest) = t.strip_prefix("C-") {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(n) = digits.parse::<u32>() {
            return (1..=40).contains(&n);
        }
    }
    false
}

/// Returns `true` when `id` lies in the Chapter 10 range `CX-019..=CX-097`.
#[must_use]
pub fn is_chapter10_id(id: &str) -> bool {
    cx_number(id).is_some_and(|n| (N10_CX_FIRST..=N10_CX_LAST).contains(&n))
}

/// Extract leading `C-nn` construction tag from `defined_in`.
#[must_use]
pub fn leading_construction(defined_in: &str) -> Option<&str> {
    let t = defined_in.trim();
    if t.starts_with("C-") && t.len() >= 4 && t.as_bytes()[2..4].iter().all(u8::is_ascii_digit) {
        Some(&t[..4])
    } else {
        None
    }
}

fn escape_md_cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ").replace('\r', "")
}

/// Deterministically render the 5-column Chapter 10 counterexample table (`CX-019..=CX-097`),
/// reproducing columns 1..=5 of the `N10-CX` specification table cell for cell.
#[must_use]
pub fn render_table(rows: &[Counterexample]) -> String {
    let mut out = String::from(
        "# Constructions counterexamples\n\n| CX | The tempting shortcut | The smallest case that breaks it | The rule it protects | Stated in |\n|---|---|---|---|---|\n",
    );
    for spec in SPEC_ROWS {
        if let Some(row) = rows.iter().find(|r| r.id == spec.id) {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} |",
                escape_md_cell(&row.id),
                escape_md_cell(&row.shortcut),
                escape_md_cell(&row.case),
                escape_md_cell(&row.rule),
                escape_md_cell(&row.defined_in),
            );
        }
    }
    out
}

/// Load known bead keys from `planning/fable/beads/integration/load_state/main/idmap.json`.
pub fn load_bead_keys(root: &Path) -> Result<BTreeSet<String>, String> {
    let path = root.join(IDMAP_PATH);
    let raw = fs::read_to_string(&path).map_err(|e| format!("read `{}`: {e}", path.display()))?;
    let mut keys = BTreeSet::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix('"')
            && let Some((key, after)) = rest.split_once('"')
            && after.trim_start().starts_with(':')
        {
            keys.insert(key.to_owned());
        }
    }
    if keys.is_empty() {
        return Err(format!("no bead keys parsed from `{}`", path.display()));
    }
    Ok(keys)
}

/// Check Chapter 10 count, range, and per-construction distribution (`cx_chapter10_count`).
pub fn check_chapter10_count(rows: &Counterexamples) -> Result<usize, String> {
    let in_range: Vec<&Counterexample> = rows
        .all()
        .iter()
        .filter(|r| is_chapter10_id(&r.id))
        .collect();
    if in_range.len() != N10_CX_COUNT {
        return Err(format!(
            "chapter 10 count is {}, expected {N10_CX_COUNT} (CX-019..=CX-097)",
            in_range.len()
        ));
    }
    for r in rows.all() {
        if !is_chapter10_id(&r.id) && is_chapter10_defined_in(&r.defined_in) {
            return Err(format!(
                "entry `{}` outside CX-019..=CX-097 carries chapter 10 defined_in `{}`",
                r.id, r.defined_in
            ));
        }
    }
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for r in &in_range {
        let Some(c) = leading_construction(&r.defined_in) else {
            return Err(format!(
                "{}: defined_in `{}` does not begin with C-nn",
                r.id, r.defined_in
            ));
        };
        if c == "C-11" {
            return Err(format!("{}: C-11 must have zero counterexamples", r.id));
        }
        *counts.entry(c).or_insert(0) += 1;
    }
    let expected: BTreeMap<&str, usize> = PER_CONSTRUCTION_COUNTS.iter().copied().collect();
    if counts != expected {
        return Err(format!(
            "per-construction counts mismatch:\n  observed={counts:?}\n  expected={expected:?}"
        ));
    }
    let cx35 = rows.get("CX-035").ok_or("missing CX-035")?;
    if !cx35.rule_ids.iter().any(|r| r == "C-10") || !cx35.rule_ids.iter().any(|r| r == "C-16") {
        return Err(format!(
            "CX-035 must name both C-10 and C-16 in rule_ids, got {:?}",
            cx35.rule_ids
        ));
    }
    Ok(in_range.len())
}

/// Check that every gate identifier cited in `rule_ids` across `CX-019..=CX-097` exists in
/// `registries/gates.toml` (`cx_gates_exist`).
pub fn check_gates_exist(rows: &Counterexamples, gates: &GateRegistry) -> Result<(), String> {
    for spec in SPEC_ROWS {
        let row = rows
            .get(spec.id)
            .ok_or_else(|| format!("missing {}", spec.id))?;
        for rid in &row.rule_ids {
            if (rid.starts_with("GATE-") || rid.starts_with("KILL-") || rid.starts_with("INT-"))
                && gates.get(rid).is_none()
            {
                return Err(format!(
                    "{}: unknown gate identifier `{rid}` in rule_ids (not in registries/gates.toml)",
                    spec.id
                ));
            }
        }
    }
    Ok(())
}

/// Check every planting bead prefix in `CX-019..=CX-097` resolves in `idmap.json`
/// (`cx_planted_by_resolves`).
pub fn check_planted_by_resolves(rows: &Counterexamples, root: &Path) -> Result<(), String> {
    let keys = load_bead_keys(root)?;
    for spec in SPEC_ROWS {
        let row = rows
            .get(spec.id)
            .ok_or_else(|| format!("missing {}", spec.id))?;
        if row.plant.is_empty() {
            return Err(format!("{}: empty plant list", spec.id));
        }
        for p in &row.plant {
            let Some((bead, rest)) = p.id.split_once(':') else {
                return Err(format!(
                    "{}: plant `{}` missing `<bead>:<plant>` separator",
                    spec.id, p.id
                ));
            };
            if rest.trim().is_empty() {
                return Err(format!(
                    "{}: plant `{}` has empty plant identifier",
                    spec.id, p.id
                ));
            }
            if !keys.contains(bead) {
                return Err(format!(
                    "{}: planting bead `{bead}` from `{}` not found in {IDMAP_PATH}",
                    spec.id, p.id
                ));
            }
            if bead != spec.planting_bead {
                return Err(format!(
                    "{}: planting bead `{bead}` disagrees with table owner `{}`",
                    spec.id, spec.planting_bead
                ));
            }
        }
    }
    Ok(())
}

/// Complete Chapter 10 integrity check run by `law:cx_constructions@host` in Tier G0.
pub fn check_chapter10(
    rows: &Counterexamples,
    root: &Path,
    opts: &CxValidationOptions<'_>,
) -> Result<usize, String> {
    let report = validate(rows, opts).map_err(|errs| format!("{errs:?}"))?;
    let chapter = report
        .chapters
        .iter()
        .find(|ch| ch.bead == "N10-CX")
        .ok_or("missing Constructions (N10-CX) chapter in validation report")?;
    if chapter.present != N10_CX_COUNT || chapter.pending {
        return Err(format!(
            "Constructions chapter present={} pending={}, expected {N10_CX_COUNT} / false",
            chapter.present, chapter.pending
        ));
    }
    let count = check_chapter10_count(rows)?;
    let gates = GateRegistry::load(root).map_err(|e| format!("load gates.toml: {e}"))?;
    check_gates_exist(rows, &gates)?;
    check_planted_by_resolves(rows, root)?;

    for spec in SPEC_ROWS {
        let row = rows
            .get(spec.id)
            .ok_or_else(|| format!("missing {}", spec.id))?;
        if row.shortcut.trim().is_empty()
            || row.case.trim().is_empty()
            || row.rule.trim().is_empty()
            || row.rule_ids.is_empty()
            || row.plant.is_empty()
        {
            return Err(format!("{}: required field empty", spec.id));
        }
        if !row.numeric || row.plan_case != PlanCase::Numbers {
            return Err(format!(
                "{}: expected numeric=true and plan_case=numbers",
                spec.id
            ));
        }
        if row.control_kind != spec.kind {
            return Err(format!(
                "{}: control_kind {:?} != expected {:?}",
                spec.id, row.control_kind, spec.kind
            ));
        }
        if row.plant[0].id != spec.plant_id {
            return Err(format!(
                "{}: plant id `{}` != expected `{}`",
                spec.id, row.plant[0].id, spec.plant_id
            ));
        }
        if spec.id == "CX-034" {
            if row.case_supplied_by != CX034_SUPPLIER {
                return Err(format!(
                    "CX-034 case_supplied_by `{}` != `{CX034_SUPPLIER}`",
                    row.case_supplied_by
                ));
            }
        } else if !row.case_supplied_by.is_empty() {
            return Err(format!(
                "{}: unexpected case_supplied_by `{}`",
                spec.id, row.case_supplied_by
            ));
        }
        if spec.id == "CX-044" {
            if row.same_as != "CX-010" {
                return Err(format!("CX-044 same_as `{}` != `CX-010`", row.same_as));
            }
        } else if !row.same_as.is_empty() {
            return Err(format!("{}: unexpected same_as `{}`", spec.id, row.same_as));
        }
        if spec.is_fact {
            if !row.label.starts_with("FACT") || row.rerun != Some(false) || !is_cx_obligation(row)
            {
                return Err(format!(
                    "{}: FACT entry must carry FACT label and rerun = false (obligation)",
                    spec.id
                ));
            }
        } else if row.label != "DESIGN" || row.rerun.is_some() {
            return Err(format!(
                "{}: DESIGN entry must carry label = DESIGN and no rerun field",
                spec.id
            ));
        }
    }

    // Check committed printouts match byte-for-byte when present under root.
    let table_path = root.join(TABLE_PATH);
    if table_path.is_file() {
        let committed_table =
            fs::read_to_string(&table_path).map_err(|e| format!("read {TABLE_PATH}: {e}"))?;
        let rendered = render_table(rows.all());
        if committed_table != rendered {
            return Err(format!(
                "{TABLE_PATH} differs from generated Chapter 10 printout"
            ));
        }
    }
    let cat_path = root.join(catalogue::COUNTEREXAMPLES_PRINTOUT_PATH);
    if cat_path.is_file() {
        let raw = fs::read(root.join(COUNTEREXAMPLES_PATH))
            .map_err(|e| format!("read {COUNTEREXAMPLES_PATH}: {e}"))?;
        let printed = catalogue::print(&raw).map_err(|e| format!("catalogue::print: {e}"))?;
        let committed_cat = fs::read_to_string(&cat_path)
            .map_err(|e| format!("read {}: {e}", cat_path.display()))?;
        if committed_cat != printed {
            return Err(format!(
                "{} differs from catalogue::print output",
                catalogue::COUNTEREXAMPLES_PRINTOUT_PATH
            ));
        }
    }

    Ok(count)
}

/// One pending Chapter 10 entry reported at milestone exit (`cx_pending_report`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PendingExitItem {
    pub cx_id: String,
    pub construction: String,
    pub construction_milestone: Milestone,
    pub kind: String,
    pub detail: String,
}

/// Resolve each construction's effective milestone from `constructions.toml` (`payoff.by` and
/// earliest gate milestone in `registries/gates.toml`) and direct table gates, defaulting to
/// `Milestone::M1` (the `N10-CX` chapter milestone) when no earlier/later milestone is recorded.
pub fn construction_milestones(root: &Path) -> Result<BTreeMap<String, Milestone>, String> {
    let gates = GateRegistry::load(root).map_err(|e| format!("load gates.toml: {e}"))?;
    let mut map: BTreeMap<String, Milestone> = BTreeMap::new();

    let constr_path = root.join(CONSTRUCTIONS_PATH);
    if constr_path.is_file() {
        let raw =
            fs::read(&constr_path).map_err(|e| format!("read `{}`: {e}", constr_path.display()))?;
        let tbl = frob_toml::parse(&raw)
            .map_err(|e| format!("parse `{}`: {e}", constr_path.display()))?;
        if let Some(TomlValue::Array(items)) = tbl.get("construction") {
            for sp in items {
                let TomlValue::Table(row) = &sp.value else {
                    continue;
                };
                let Some(cid) = row.get("id").and_then(TomlValue::as_str) else {
                    continue;
                };
                let mut earliest: Option<Milestone> = None;
                if let Some(TomlValue::Table(payoff)) = row.get("payoff")
                    && let Some(by) = payoff.get("by").and_then(TomlValue::as_str)
                    && let Some(m) = Milestone::parse(by.trim())
                {
                    earliest = Some(earliest.map_or(m, |cur| cur.min(m)));
                }
                if let Some(TomlValue::Array(glist)) = row.get("gates") {
                    for gsp in glist {
                        if let Some(gid) = gsp.value.as_str()
                            && let Some(grow) = gates.get(gid)
                            && let Some(m) = Milestone::parse(grow.milestone.trim())
                        {
                            earliest = Some(earliest.map_or(m, |cur| cur.min(m)));
                        }
                    }
                }
                if let Some(m) = earliest {
                    map.insert(cid.to_owned(), m);
                }
            }
        }
    }

    // Also incorporate direct gates from SPEC_ROWS (e.g. C-28..C-40) when not yet in constructions.toml.
    for spec in SPEC_ROWS {
        for gid in spec.direct_gates {
            if let Some(grow) = gates.get(gid)
                && let Some(m) = Milestone::parse(grow.milestone.trim())
            {
                map.entry(spec.construction.to_owned())
                    .and_modify(|cur| {
                        if m < *cur {
                            *cur = m;
                        }
                    })
                    .or_insert(m);
            }
        }
    }

    for &(cid, _) in PER_CONSTRUCTION_COUNTS {
        map.entry(cid.to_owned()).or_insert(Milestone::M1);
    }
    Ok(map)
}

/// Build the deterministic exit report of pending Chapter 10 entries (open undisposed findings
/// in `seed_findings.toml` or `obligation` controls in `controls.toml`) whose construction's
/// milestone has passed (`<= exit_milestone`).
pub fn pending_past_milestone_report(
    root: &Path,
    exit_milestone: Milestone,
    controls: &[Control],
    findings: &SeedFindings,
) -> Result<Vec<PendingExitItem>, String> {
    let milestones = construction_milestones(root)?;
    let spec_by_id: BTreeMap<&str, &Cx10Spec> = SPEC_ROWS.iter().map(|s| (s.id, s)).collect();
    let mut items = Vec::new();

    for ctrl in controls {
        if ctrl.state == ControlState::Obligation
            && let Some(spec) = spec_by_id.get(ctrl.seed.as_str())
        {
            let ms = milestones
                .get(spec.construction)
                .copied()
                .unwrap_or(Milestone::M1);
            if ms <= exit_milestone {
                items.push(PendingExitItem {
                    cx_id: spec.id.to_owned(),
                    construction: spec.construction.to_owned(),
                    construction_milestone: ms,
                    kind: "obligation".to_owned(),
                    detail: format!(
                        "{} ({}) remains state=obligation past construction milestone {}",
                        ctrl.id,
                        spec.id,
                        ms.as_str()
                    ),
                });
            }
        }
    }

    for f in &findings.findings {
        if f.disposition.trim().is_empty()
            && let Some(spec) = spec_by_id.get(f.entry.as_str())
        {
            let ms = milestones
                .get(spec.construction)
                .copied()
                .unwrap_or(Milestone::M1);
            if ms <= exit_milestone {
                items.push(PendingExitItem {
                    cx_id: spec.id.to_owned(),
                    construction: spec.construction.to_owned(),
                    construction_milestone: ms,
                    kind: format!("finding:{}", f.reason.as_str()),
                    detail: format!(
                        "open finding {} on {} (rule `{}`) past construction milestone {}",
                        f.reason.as_str(),
                        spec.id,
                        f.rule,
                        ms.as_str()
                    ),
                });
            }
        }
    }

    items.sort();
    items.dedup();
    Ok(items)
}

const LAW_ENTRY_ID: &str = "law:cx_constructions@host";

/// Wire `law:cx_constructions@host` (`N10-CX`) and the `cx_constructions` / `cx_` filter
/// extensions into the G0 `TierTable`.
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    entries.push(Entry {
        id: LAW_ENTRY_ID,
        tier: base.tier(),
        site: Site::Host,
        gates: &["GATE-GAUNT-01"],
        controls: &["NC-0001"],
        milestone: Milestone::M1,
        budget: Budget::DEFAULT,
        target_count: None,
        run: |ctx| {
            let root = &ctx.workspace_root;
            let res = Counterexamples::load(root)
                .map_err(|e| e.to_string())
                .and_then(|(rows, _)| {
                    check_chapter10(&rows, root, &CxValidationOptions::for_root(root))
                });
            match res {
                Ok(n) => Outcome::pass(Measured::exact(
                    "constructions_cx_rows",
                    n.to_string(),
                    "rows",
                    "79",
                )),
                Err(why) => Outcome::fail(why),
            }
        },
    });
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())?
        .with_extensions(&[
            FilterExtension {
                name: "cx_constructions",
                prefix: "cx_constructions",
                resolve: |suffix, args, _| {
                    if !suffix.is_empty() || !args.is_empty() {
                        return Err("cx_constructions takes no arguments".into());
                    }
                    Ok(FilterResolution {
                        entry_ids: vec![LAW_ENTRY_ID.into()],
                        count_override: None,
                    })
                },
            },
            FilterExtension {
                name: "cx_prefix",
                prefix: "cx_",
                resolve: |suffix, args, table| {
                    if !suffix.is_empty() || !args.is_empty() {
                        return Err(format!(
                            "unrecognized cx_ filter `cx_{suffix}` (use `cx_` or a specific chapter filter)"
                        ));
                    }
                    let ids: Vec<String> = table
                        .entries()
                        .iter()
                        .filter(|e| e.id.starts_with("law:cx_"))
                        .map(|e| e.id.to_owned())
                        .collect();
                    if ids.is_empty() {
                        return Err("no law:cx_* entries registered in TierTable".into());
                    }
                    Ok(FilterResolution {
                        entry_ids: ids,
                        count_override: None,
                    })
                },
            },
        ])
}
