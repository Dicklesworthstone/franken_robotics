#![deny(unsafe_code)]

//! Independent mathematical and coherence review records for the sixty-six late-added
//! mechanisms (`N00-32`, Appendix K.5, §45.12).
//!
//! Parses and validates `docs/provenance/late_review.toml` (`schema = "frob.late_review/1"`),
//! paired with two append-only rounds in `docs/provenance/review_log.toml` (one round for the
//! mathematical pass and one round for the coherence pass).
//!
//! Determinism class D0; zero `unsafe`; prints nothing (rule L-7); strict TOML and JSON
//! parsing via `frob-core`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::json::{self, Json, Limits as JsonLimits};
use frob_core::registry::toml::{self, Fields, Spanned, Table, TomlError, Value};

use crate::review_log::ReviewLog;

/// Schema identifier of `docs/provenance/late_review.toml`.
pub const LATE_REVIEW_SCHEMA: &str = "frob.late_review/1";

/// Repository-relative path to the structured 66-mechanism review records.
pub const LATE_REVIEW_TOML_PATH: &str = "docs/provenance/late_review.toml";

/// Expected number of late-added mechanisms in `N00-32` Table 1 and Step 7.
pub const EXPECTED_MECHANISM_COUNT: usize = 66;

/// Required blocking label on any bead carrying an open critical review finding (`N00-32` step 6).
pub const BLOCKED_BY_REVIEW_LABEL: &str = "blocked-by-review";

/// Violation rule identifiers emitted by `N00-32` review checks.
pub const RULE_MECHANISM_MISSING: &str = "late_review.mechanism-missing";
pub const RULE_MECHANISM_DUPLICATE: &str = "late_review.mechanism-duplicate";
pub const RULE_MECHANISM_UNKNOWN: &str = "late_review.mechanism-unknown";
pub const RULE_SUBSYSTEM_MISMATCH: &str = "late_review.subsystem-mismatch";
pub const RULE_BEADS_MISMATCH: &str = "late_review.beads-mismatch";
pub const RULE_GATES_MISMATCH: &str = "late_review.gates-mismatch";
pub const RULE_INDEPENDENCE_MISSING: &str = "late_review.independence-missing";
pub const RULE_RECOMPUTE_MISSING: &str = "late_review.recompute-missing";
pub const RULE_RECOMPUTE_MISMATCH_UNRECORDED: &str = "late_review.recompute-mismatch-unrecorded";
pub const RULE_VERDICT_INCONSISTENT: &str = "late_review.verdict-inconsistent";
pub const RULE_FINDING_DISPOSITION_INVALID: &str = "late_review.finding-disposition-invalid";
pub const RULE_CRITICAL_ON_READY_BEAD: &str = "late_review.critical-on-ready-bead";
pub const RULE_ROUND_LINK_INVALID: &str = "late_review.round-link-invalid";

/// Canonical 66 late-added mechanisms from `N00-32` Table 1 and Step 7.
pub struct ExpectedMechanism {
    pub table_idx: u32,
    pub subsystem: &'static str,
    pub mechanism: &'static str,
    pub gates: &'static [&'static str],
    pub beads: &'static [&'static str],
}

pub const EXPECTED_SIXTY_SIX: &[ExpectedMechanism] = &[
    ExpectedMechanism {
        table_idx: 1,
        subsystem: "Marrow",
        mechanism: "A circle-valued joint needs periodic laws, or its turn count",
        gates: &["GATE-MARROW-06"],
        beads: &["N13-34", "N13-35", "N13-36", "N13-37", "BD-012", "N13-11"],
    },
    ExpectedMechanism {
        table_idx: 2,
        subsystem: "Skeleton",
        mechanism: "Module capability tables and the composed quasi-static screen",
        gates: &["GATE-SKEL-09", "GATE-SKEL-10", "KILL-SKEL-CELL"],
        beads: &[
            "N14b-27", "N14b-28", "N14b-29", "N14b-32", "N14b-30", "N14b-31",
        ],
    },
    ExpectedMechanism {
        table_idx: 3,
        subsystem: "Skeleton",
        mechanism: "Folding fixed joints, and reduced models",
        gates: &["GATE-SKEL-11"],
        beads: &["N33c-41", "N14b-33", "N14b-34", "N14b-24"],
    },
    ExpectedMechanism {
        table_idx: 4,
        subsystem: "Sinew",
        mechanism: "Coupled transmissions: the torque set, the rotor energy and the direction witness",
        gates: &["GATE-SINEW-10"],
        beads: &[
            "N15b-10", "N15b-11", "N15b-12", "N15b-13", "N15-CX", "N33c-43",
        ],
    },
    ExpectedMechanism {
        table_idx: 5,
        subsystem: "Kinesis",
        mechanism: "Row-class solve queues",
        gates: &["GATE-KIN-08", "KILL-ROWQUEUE"],
        beads: &[
            "N16c-12", "N16c-13", "N16c-14", "N16c-15", "N16c-16", "N16c-17",
        ],
    },
    ExpectedMechanism {
        table_idx: 6,
        subsystem: "Kinesis",
        mechanism: "Decoupled stepping of separated robots in one world",
        gates: &["GATE-KIN-09", "KILL-INTERACT"],
        beads: &["N16c-18", "N16c-19", "N16c-20", "N16c-21", "N16c-22"],
    },
    ExpectedMechanism {
        table_idx: 7,
        subsystem: "Kinesis",
        mechanism: "Step adjoints through the converged contact solve",
        gates: &["GATE-KIN-10", "KILL-STEPADJOINT"],
        beads: &[
            "N16c-23", "N16c-24", "N16c-25", "N16c-26", "N16c-27", "N16c-28",
        ],
    },
    ExpectedMechanism {
        table_idx: 8,
        subsystem: "Kinesis",
        mechanism: "Closed-form elimination of single-loop planar closures",
        gates: &["GATE-KIN-11", "KILL-LOOPELIM"],
        beads: &[
            "N16c-29", "N16c-30", "N16c-31", "N16c-32", "N16c-33", "N16c-34",
        ],
    },
    ExpectedMechanism {
        table_idx: 9,
        subsystem: "Kinesis",
        mechanism: "Ancestor-sparse assembly and the solve-stage ledger",
        gates: &["GATE-KIN-12", "KILL-ANCESTOR", "KILL-TREEOP"],
        beads: &[
            "N16c-35", "N16c-36", "N16c-37", "N16c-38", "N16c-39", "N16c-40",
        ],
    },
    ExpectedMechanism {
        table_idx: 10,
        subsystem: "Kinesis",
        mechanism: "A held command and the step that integrates it",
        gates: &["GATE-KIN-13"],
        beads: &["N16c-41", "N16c-42", "N16c-43", "N16c-44", "N16c-45"],
    },
    ExpectedMechanism {
        table_idx: 11,
        subsystem: "Phylum",
        mechanism: "Limb-archetype kernels",
        gates: &["GATE-PHYLUM-09", "KILL-LIMBKERNEL"],
        beads: &[
            "N17b-23", "N17b-24", "N17b-28", "N17b-25", "N17b-26", "N17b-27",
        ],
    },
    ExpectedMechanism {
        table_idx: 12,
        subsystem: "Traction",
        mechanism: "Response batches: anchor, acceptance, known answers, gate",
        gates: &["GATE-TRAC-11", "KILL-RESPONSE"],
        beads: &["N18b-39", "N18b-40", "N18b-41", "N18b-42"],
    },
    ExpectedMechanism {
        table_idx: 13,
        subsystem: "Traction",
        mechanism: "Swept bounds enclose arcs",
        gates: &["GATE-TRAC-12"],
        beads: &["N33c-44", "N18b-43", "N18b-44", "N18b-23"],
    },
    ExpectedMechanism {
        table_idx: 14,
        subsystem: "Habitat",
        mechanism: "Far-field field reuse across forks",
        gates: &["GATE-HAB-15", "KILL-FARFIELD"],
        beads: &["N19c-33", "N19c-34", "N19c-35", "N19c-36", "N19c-37"],
    },
    ExpectedMechanism {
        table_idx: 15,
        subsystem: "Habitat",
        mechanism: "Scaled instances: distances, normals and ray parameters in world metres",
        gates: &["GATE-HAB-16"],
        beads: &[
            "N33c-25", "N33c-46", "N19c-38", "N19c-39", "N19c-40", "BD-163",
        ],
    },
    ExpectedMechanism {
        table_idx: 16,
        subsystem: "Sensorium",
        mechanism: "Force sensors act on a force history: filter, clip and integrate in a declared order",
        gates: &["GATE-SENS-15"],
        beads: &["N20b-28", "N20b-29", "N20b-30", "N20b-31", "N20b-16"],
    },
    ExpectedMechanism {
        table_idx: 17,
        subsystem: "Sensorium",
        mechanism: "Visibility under self-occlusion, and sensor mounts as design variables",
        gates: &["GATE-SENS-16", "GATE-SENS-17", "KILL-VISIBILITY"],
        beads: &[
            "N20b-32", "N20b-33", "N20b-34", "N20b-36", "N20b-37", "N20b-38",
        ],
    },
    ExpectedMechanism {
        table_idx: 18,
        subsystem: "Sensorium",
        mechanism: "Sampled readings: impacts in an exposure, encoder unwrapping, the load-cell cut",
        gates: &["GATE-SENS-18"],
        beads: &["N20b-39", "N20b-40", "N20b-41", "N20b-42", "N20b-16"],
    },
    ExpectedMechanism {
        table_idx: 19,
        subsystem: "Spark",
        mechanism: "Counts beyond 2\u{00b3}\u{00b2} without 64-bit atomics",
        gates: &["GATE-SPARK-23"],
        beads: &[
            "N21c-39", "N21c-40", "N21c-41", "N21c-42", "N21c-43", "N21c-02", "N21c-31",
        ],
    },
    ExpectedMechanism {
        table_idx: 20,
        subsystem: "Reflex",
        mechanism: "A lifted linear planning model for one soft-soil regime",
        gates: &["GATE-REFLEX-10", "KILL-SOILLIFT"],
        beads: &[
            "N22c-21", "N22c-23", "N22c-24", "N22c-25", "N22c-26", "N22c-22", "BD-252",
        ],
    },
    ExpectedMechanism {
        table_idx: 21,
        subsystem: "Reflex",
        mechanism: "The pre-slip aliasing fixture and the sampled-data backup domain",
        gates: &["GATE-SHIELD-06"],
        beads: &[
            "N22c-27", "N22c-28", "N22c-29", "BD-338", "BD-339", "N22b-20", "N22b-25",
        ],
    },
    ExpectedMechanism {
        table_idx: 22,
        subsystem: "Reflex",
        mechanism: "The sampling controller as the delivered controller",
        gates: &["GATE-REFLEX-11", "KILL-MPCRECORD"],
        beads: &[
            "N22c-30", "N22c-31", "N22c-32", "N22c-33", "N22c-34", "BD-252", "N22a-25", "N22a-26",
            "BD-331",
        ],
    },
    ExpectedMechanism {
        table_idx: 23,
        subsystem: "Reflex",
        mechanism: "Orbits of a loop with no clock: the free period and the trivial multiplier",
        gates: &["GATE-GAIT-01", "GATE-GAIT-04", "KILL-FREEPERIOD"],
        beads: &[
            "N22c-35", "N22c-36", "N22c-37", "N22c-38", "N22c-39", "BD-334", "N22a-38", "N22a-39",
        ],
    },
    ExpectedMechanism {
        table_idx: 24,
        subsystem: "Reflex",
        mechanism: "Stability over admitted sequences of strides",
        gates: &["GATE-GAIT-05", "KILL-STRIDESEQ"],
        beads: &["N22c-40", "N22c-41", "N22c-42", "N22c-43"],
    },
    ExpectedMechanism {
        table_idx: 25,
        subsystem: "Reflex",
        mechanism: "Sampled damping, and the work of a held command",
        gates: &["GATE-SHIELD-07"],
        beads: &[
            "N22c-44", "N22c-45", "N22c-46", "BD-338", "N22b-13", "N22b-24",
        ],
    },
    ExpectedMechanism {
        table_idx: 26,
        subsystem: "Cortex",
        mechanism: "The joint law of sampled actions",
        gates: &["GATE-CORTEX-18"],
        beads: &["N33c-37", "N33c-40", "N23b-29", "N23b-30"],
    },
    ExpectedMechanism {
        table_idx: 27,
        subsystem: "Cortex",
        mechanism: "The actor's information contract covers every field it can read",
        gates: &["GATE-CORTEX-19"],
        beads: &["N23b-31", "N23b-32", "BD-301"],
    },
    ExpectedMechanism {
        table_idx: 28,
        subsystem: "Cortex",
        mechanism: "A threshold crossing is not attainment",
        gates: &["GATE-CORTEX-05", "GATE-CORTEX-20"],
        beads: &["N24b-06", "N23b-33", "N23b-34", "BD-218"],
    },
    ExpectedMechanism {
        table_idx: 29,
        subsystem: "Cortex",
        mechanism: "The winner check for a selecting rung",
        gates: &["GATE-CORTEX-21"],
        beads: &["N23b-35", "BD-328"],
    },
    ExpectedMechanism {
        table_idx: 30,
        subsystem: "Cortex",
        mechanism: "Short-horizon gradient training with design parameters",
        gates: &["GATE-CORTEX-22", "KILL-SHORTGRAD"],
        beads: &["N23b-36", "N23b-37", "N23b-38", "N23b-39"],
    },
    ExpectedMechanism {
        table_idx: 31,
        subsystem: "Arena",
        mechanism: "Traction capacity is a slice of the wrench set at the commanded wrench",
        gates: &["GATE-ARENA-10"],
        beads: &["N24b-12", "N24c-17", "N24c-18", "N24c-19"],
    },
    ExpectedMechanism {
        table_idx: 32,
        subsystem: "Arena",
        mechanism: "Auditing a task before any design runs on it: foil bodies and intent invariants",
        gates: &["GATE-ARENA-11", "KILL-FOIL"],
        beads: &[
            "BD-259", "N24b-16", "N24b-10", "N24c-20", "N24c-21", "N24c-22", "N24c-23", "N24c-24",
            "N24c-25", "N24c-26", "N24c-28",
        ],
    },
    ExpectedMechanism {
        table_idx: 33,
        subsystem: "Arena",
        mechanism: "The item bank: importance sampling of battery items for close comparisons",
        gates: &["GATE-ARENA-12", "GATE-ARENA-13", "KILL-ITEMBANK"],
        beads: &[
            "N24c-29", "N24c-30", "N24c-31", "N24c-32", "N24c-33", "N24c-34", "N24c-35",
        ],
    },
    ExpectedMechanism {
        table_idx: 34,
        subsystem: "Arena",
        mechanism: "Exposure domains and the coupling test",
        gates: &["GATE-ARENA-14", "KILL-COUPLING"],
        beads: &[
            "N24c-36", "N24c-37", "N24c-38", "N24c-39", "N24c-40", "N24c-41",
        ],
    },
    ExpectedMechanism {
        table_idx: 35,
        subsystem: "Arena",
        mechanism: "The idle arm of the task audit",
        gates: &["GATE-ARENA-15"],
        beads: &["N24c-27", "N24c-28", "N24c-22"],
    },
    ExpectedMechanism {
        table_idx: 36,
        subsystem: "Augur",
        mechanism: "Chance claims transport only through a coupling",
        gates: &["GATE-AUGUR-25", "KILL-COUPLING"],
        beads: &[
            "N25e-01", "N25e-02", "N25e-03", "N25e-04", "N25e-05", "N25e-06", "N25e-45",
        ],
    },
    ExpectedMechanism {
        table_idx: 37,
        subsystem: "Augur",
        mechanism: "No monotone fill without a proof of monotonicity",
        gates: &["GATE-AUGUR-26"],
        beads: &["N25e-07", "N25e-08", "N25e-09", "BD-302"],
    },
    ExpectedMechanism {
        table_idx: 38,
        subsystem: "Augur",
        mechanism: "Monomial screens in exponent coordinates",
        gates: &["GATE-AUGUR-27"],
        beads: &["N25e-10", "N25e-11", "N25e-12", "N12-14"],
    },
    ExpectedMechanism {
        table_idx: 39,
        subsystem: "Augur",
        mechanism: "Utility brackets and the dominance stop",
        gates: &["GATE-AUGUR-28", "KILL-AUGUR-BRACKET"],
        beads: &["N25e-13", "N25e-14", "N25e-15", "N25e-16", "N25e-17"],
    },
    ExpectedMechanism {
        table_idx: 40,
        subsystem: "Augur",
        mechanism: "Placement and sizing along a prescribed motion",
        gates: &["GATE-AUGUR-29", "KILL-SYNTH-REGRESSOR"],
        beads: &["N25e-18", "N25e-19", "N25e-20", "N25e-21", "N25e-22"],
    },
    ExpectedMechanism {
        table_idx: 41,
        subsystem: "Augur",
        mechanism: "Weak-variable enclosure and the split set",
        gates: &["GATE-AUGUR-30", "KILL-WEAKVAR"],
        beads: &[
            "BD-358", "N25e-23", "N25e-24", "N25e-25", "N25e-26", "N25e-27",
        ],
    },
    ExpectedMechanism {
        table_idx: 42,
        subsystem: "Augur",
        mechanism: "The controller class is part of a family answer",
        gates: &["GATE-AUGUR-31"],
        beads: &["N25e-28", "N25e-29", "N25e-30", "N25e-45"],
    },
    ExpectedMechanism {
        table_idx: 43,
        subsystem: "Augur",
        mechanism: "Docking to a finite tolerance over a continuous gain interval",
        gates: &["GATE-AUGUR-32"],
        beads: &["N25e-31", "N25e-32", "N25e-33"],
    },
    ExpectedMechanism {
        table_idx: 44,
        subsystem: "Augur",
        mechanism: "Channel laws: the joint error law of repeated reads, and the code that carries a label",
        gates: &["GATE-AUGUR-33"],
        beads: &[
            "N25e-34", "N25e-35", "N25e-36", "N25e-37", "BD-294", "N25e-45",
        ],
    },
    ExpectedMechanism {
        table_idx: 45,
        subsystem: "Augur",
        mechanism: "Shared nuisance parameters, and the probe for four admitted laws",
        gates: &["GATE-AUGUR-34", "KILL-AUGUR-PROBE"],
        beads: &["N25e-38", "N25e-39", "N25e-40", "N25e-41", "N25e-45"],
    },
    ExpectedMechanism {
        table_idx: 46,
        subsystem: "Augur",
        mechanism: "Sizing witnesses for fixed points, and Pareto coverage of a catalog",
        gates: &["GATE-AUGUR-35"],
        beads: &["N25e-42", "N25e-43", "N25e-44", "N25e-45"],
    },
    ExpectedMechanism {
        table_idx: 47,
        subsystem: "Autopsy",
        mechanism: "Attribution in single precision on the originating tier",
        gates: &["GATE-AUTOPSY-03", "GATE-AUTOPSY-09", "KILL-ENSEMBLE"],
        beads: &[
            "N27b-22", "N27b-23", "N27b-24", "N27b-25", "N27b-07", "N27b-26", "N27b-21", "N27b-03",
            "N27-CX", "N27b-27", "N27b-16", "N27b-28", "N27b-29",
        ],
    },
    ExpectedMechanism {
        table_idx: 48,
        subsystem: "Atelier",
        mechanism: "Controller-budget curves and the controller-limited label",
        gates: &["GATE-ATEL-17", "GATE-ATEL-18", "KILL-BUDGETCURVE"],
        beads: &[
            "N28c-32", "N28c-33", "N28c-34", "N28c-35", "N28c-36", "N28c-37", "N28c-38", "N28c-39",
            "N28c-40", "N28c-41", "N28c-12",
        ],
    },
    ExpectedMechanism {
        table_idx: 49,
        subsystem: "Atelier",
        mechanism: "The reuse ledger: three columns, never summed",
        gates: &["GATE-ATEL-19"],
        beads: &["N28c-42", "N28c-43", "N28c-44", "N28c-45"],
    },
    ExpectedMechanism {
        table_idx: 50,
        subsystem: "Chronicle",
        mechanism: "The solver's kinetic-energy correction is not heat",
        gates: &["GATE-CHRON-14"],
        beads: &[
            "N29b-20", "N29b-21", "N29b-22", "N29b-23", "N29b-24", "BD-092", "BD-208", "N24a-37",
        ],
    },
    ExpectedMechanism {
        table_idx: 51,
        subsystem: "Ground",
        mechanism: "Exposure delay and mount translation on a straight pass",
        gates: &["GATE-GROUND-03", "GATE-GROUND-11"],
        beads: &["N30b-29", "N30b-30", "BD-388", "N30-CX"],
    },
    ExpectedMechanism {
        table_idx: 52,
        subsystem: "Foundry",
        mechanism: "Packet review as an imported record",
        gates: &["GATE-FOUNDRY-13", "KILL-PACKET"],
        beads: &[
            "N31b-30", "N31b-31", "N31b-32", "N31b-33", "N31b-34", "N31b-44",
        ],
    },
    ExpectedMechanism {
        table_idx: 53,
        subsystem: "Foundry",
        mechanism: "Referee re-extraction of load cases that enter a build packet",
        gates: &["GATE-FOUNDRY-14"],
        beads: &["N31b-35", "N31b-36", "N31b-37", "BD-400", "BD-408"],
    },
    ExpectedMechanism {
        table_idx: 54,
        subsystem: "Foundry",
        mechanism: "Member sizing as a validity check in screening",
        gates: &["GATE-FOUNDRY-15"],
        beads: &[
            "N31b-38", "N31b-39", "N31b-40", "N31b-41", "N31b-42", "N31b-43",
        ],
    },
    ExpectedMechanism {
        table_idx: 55,
        subsystem: "Tether",
        mechanism: "The agent diagnosis battery",
        gates: &["GATE-TETHER-01", "GATE-TETHER-13", "GATE-TETHER-15"],
        beads: &["N32b-37", "N32b-38", "N32b-39"],
    },
    ExpectedMechanism {
        table_idx: 56,
        subsystem: "Tether",
        mechanism: "The offline replay packet",
        gates: &["GATE-TETHER-16", "KILL-REPLAYPACK"],
        beads: &[
            "N24a-41", "N32b-40", "N32b-41", "N32b-42", "N32b-43", "N32b-32", "N32b-13",
        ],
    },
    ExpectedMechanism {
        table_idx: 57,
        subsystem: "Suite",
        mechanism: "Further foundation facts and their admission tests",
        gates: &["GATE-WS-06"],
        beads: &[
            "FD-FTX-01",
            "FD-F3D-01",
            "FD-FT-01",
            "N33c-36",
            "N33c-37",
            "N33c-38",
            "N33c-39",
            "N33c-40",
            "N33c-47",
            "FD-FSIM-32",
            "N33c-28",
        ],
    },
    ExpectedMechanism {
        table_idx: 58,
        subsystem: "Suite",
        mechanism: "Six later foundation facts and their admission tests",
        gates: &["GATE-WS-09"],
        beads: &[
            "NF-07", "NF-12", "NF-08", "NF-09", "NF-10", "NF-11", "N33c-41", "N33c-42", "N33c-43",
            "N33c-44", "N33c-45", "N33c-46", "N33c-47", "N33c-48",
        ],
    },
    ExpectedMechanism {
        table_idx: 59,
        subsystem: "Workspace",
        mechanism: "The canonical reader and writer, and JSON features that unify across the build",
        gates: &["GATE-WS-05"],
        beads: &["N33c-38", "N34-17", "N34-18", "N34-20", "N34-04", "N34-21"],
    },
    ExpectedMechanism {
        table_idx: 60,
        subsystem: "Gauntlet",
        mechanism: "Known answers adopted from corrected fixtures",
        gates: &["GATE-FID-09"],
        beads: &[
            "N38-KA", "N38-CX", "N38b-40", "N38b-43", "N38b-45", "N38b-46",
        ],
    },
    ExpectedMechanism {
        table_idx: 61,
        subsystem: "Gauntlet",
        mechanism: "Known answers adopted from late fixtures",
        gates: &["GATE-GAUNT-11"],
        beads: &[
            "N38-KA", "N38-CX", "N38b-39", "N38b-40", "N38b-41", "N38b-42", "N38b-43", "N38b-44",
            "N38b-45", "N38b-46",
        ],
    },
    ExpectedMechanism {
        table_idx: 62,
        subsystem: "Ten-fold test",
        mechanism: "Estimating the ratio, and the smallest suite that can certify",
        gates: &["GATE-TENFOLD-10"],
        beads: &["N39b-34", "N39b-35", "N39b-36", "N39b-16"],
    },
    ExpectedMechanism {
        table_idx: 63,
        subsystem: "Ten-fold test",
        mechanism: "Rival arms, protocol controls and the sealed suite",
        gates: &["GATE-TENFOLD-11", "GATE-TENFOLD-12"],
        beads: &[
            "N39b-37", "N39b-38", "N39b-39", "N39b-40", "N39b-41", "N39b-42",
        ],
    },
    ExpectedMechanism {
        table_idx: 64,
        subsystem: "Ten-fold test",
        mechanism: "Three arms, the recovery ratio and the phase ablations",
        gates: &["GATE-TENFOLD-13"],
        beads: &["N39b-43", "N39b-44", "N39b-45", "N39b-46", "N39b-47"],
    },
    ExpectedMechanism {
        table_idx: 65,
        subsystem: "Risks",
        mechanism: "Four risks that follow from late foundation facts",
        gates: &["GATE-WS-07"],
        beads: &[
            "N41-RISK1",
            "N41-RISK3",
            "N41-RISK2",
            "N41-02",
            "N41-31",
            "N41-32",
            "N41-37",
            "N41-CX",
        ],
    },
    ExpectedMechanism {
        table_idx: 66,
        subsystem: "Definition of done",
        mechanism: "The order in which evidence is procured, and complete dispositions",
        gates: &["GATE-WS-08"],
        beads: &["N41-29", "N41-30"],
    },
];

/// Errors while reading or parsing `docs/provenance/late_review.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LateReviewError {
    Io(String),
    Toml(String),
    Schema(String),
}

impl fmt::Display for LateReviewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "late_review I/O error: {msg}"),
            Self::Toml(msg) => write!(f, "late_review TOML error: {msg}"),
            Self::Schema(msg) => write!(f, "late_review schema error: {msg}"),
        }
    }
}

impl std::error::Error for LateReviewError {}

impl From<TomlError> for LateReviewError {
    fn from(err: TomlError) -> Self {
        Self::Toml(err.to_string())
    }
}

/// One validation violation produced while auditing `docs/provenance/late_review.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LateReviewViolation {
    pub rule: &'static str,
    pub subject: String,
    pub message: String,
}

impl fmt::Display for LateReviewViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} [{}]: {}", self.rule, self.subject, self.message)
    }
}

impl std::error::Error for LateReviewViolation {}

/// Review pass kind (`N00-32`: mathematical pass; coherence pass).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReviewPass {
    Math,
    Coherence,
}

impl ReviewPass {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "math" => Some(Self::Math),
            "coherence" => Some(Self::Coherence),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Math => "math",
            Self::Coherence => "coherence",
        }
    }
}

/// Review verdict for one mechanism in one pass (`N00-32` step 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Clean,
    Findings,
}

impl Verdict {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "clean" => Some(Self::Clean),
            "findings" => Some(Self::Findings),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Findings => "findings",
        }
    }
}

/// Finding severity (`N00-32` step 5 / rounds 9 & 10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Critical,
    Major,
    Minor,
}

impl Severity {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "critical" => Some(Self::Critical),
            "major" => Some(Self::Major),
            "minor" => Some(Self::Minor),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::Major => "major",
            Self::Minor => "minor",
        }
    }
}

/// Finding disposition (`N00-32` step 6: applied | rejected | deferred).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindingDisposition {
    Applied,
    Rejected,
    Deferred,
}

impl FindingDisposition {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "applied" => Some(Self::Applied),
            "rejected" => Some(Self::Rejected),
            "deferred" => Some(Self::Deferred),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Rejected => "rejected",
            Self::Deferred => "deferred",
        }
    }
}

/// Lifecycle state of a finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindingStatus {
    Open,
    Closed,
}

impl FindingStatus {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "open" => Some(Self::Open),
            "closed" => Some(Self::Closed),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closed => "closed",
        }
    }
}

/// Recomputation or check summary counts for one mechanism record (`N00-32` step 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecomputeCounts {
    pub count: u32,
    pub mismatches: u32,
}

/// One finding attached to a late-mechanism review record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LateFinding {
    pub id: String,
    pub severity: Severity,
    pub location: String,
    pub bead: String,
    pub statement: String,
    pub evidence: String,
    pub replacement: String,
    pub disposition: FindingDisposition,
    pub disposition_ref: String,
    pub status: FindingStatus,
}

/// One mechanism review record for one pass (`math` or `coherence`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MechanismRecord {
    pub mechanism: String,
    pub subsystem: String,
    pub priority_rank: u32,
    pub pass: ReviewPass,
    pub round: u32,
    pub beads: Vec<String>,
    pub gates: Vec<String>,
    pub reviewer_independence: String,
    pub values_recomputed: Option<RecomputeCounts>,
    pub verdict: Verdict,
    pub findings: Vec<LateFinding>,
}

/// Complete `N00-32` two-pass late-mechanism review document (`frob.late_review/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LateReview {
    pub schema: String,
    pub math_round: u32,
    pub coherence_round: u32,
    pub records: Vec<MechanismRecord>,
}

/// Bead tracker state snapshot used to enforce `critical_finding_blocks_ready_label`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BeadState {
    pub key: String,
    pub status: String,
    pub labels: BTreeSet<String>,
    /// Number of `type = "blocks"` dependencies whose target bead is not yet `closed`.
    pub unmet_blockers: usize,
}

impl BeadState {
    /// True when this bead is marked ready for implementation (active status, zero unmet
    /// blocking dependencies, and lacking `blocked-by-review`).
    #[must_use]
    pub fn is_marked_ready(&self) -> bool {
        let active = matches!(
            self.status.as_str(),
            "open" | "ready" | "in_progress" | "rework"
        );
        active && self.unmet_blockers == 0 && !self.labels.contains(BLOCKED_BY_REVIEW_LABEL)
    }
}

impl LateReview {
    /// Parse and strictly validate `docs/provenance/late_review.toml` bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, LateReviewError> {
        let root = toml::parse(bytes)?;
        let mut fields = Fields::new(root, "late_review");

        let schema = fields.require_str("schema")?;
        if schema != LATE_REVIEW_SCHEMA {
            return Err(fields.fail(LateReviewError::Schema(format!(
                "expected schema `{LATE_REVIEW_SCHEMA}`, got `{schema}`"
            ))));
        }
        let math_round = require_pos_u32(&mut fields, "math_round", "late_review")?;
        let coherence_round = require_pos_u32(&mut fields, "coherence_round", "late_review")?;
        if coherence_round <= math_round {
            return Err(fields.fail(LateReviewError::Schema(format!(
                "coherence_round ({coherence_round}) must be greater than math_round ({math_round})"
            ))));
        }

        let raw_records = fields.require_array("record")?;
        fields.finish()?;

        let mut records = Vec::with_capacity(raw_records.len());
        let mut seen_finding_ids = BTreeSet::new();
        for (idx, item) in raw_records.into_iter().enumerate() {
            let tbl = expect_table(item, &format!("record[{idx}]"))?;
            let rec = parse_record(tbl, idx, math_round, coherence_round, &mut seen_finding_ids)?;
            records.push(rec);
        }

        Ok(Self {
            schema,
            math_round,
            coherence_round,
            records,
        })
    }

    /// Load `docs/provenance/late_review.toml` relative to `repo_root`.
    pub fn load(repo_root: &Path) -> Result<Self, LateReviewError> {
        let path = repo_root.join(LATE_REVIEW_TOML_PATH);
        let bytes = fs::read(&path).map_err(|e| {
            LateReviewError::Io(format!("failed to read `{}`: {e}", path.display()))
        })?;
        Self::from_bytes(&bytes)
    }

    /// Count findings across a given pass partitioned as `(critical, major, minor)`.
    #[must_use]
    pub fn severity_counts(&self, pass: ReviewPass) -> (u32, u32, u32) {
        let mut crit = 0u32;
        let mut maj = 0u32;
        let mut min = 0u32;
        for rec in self.records.iter().filter(|r| r.pass == pass) {
            for f in &rec.findings {
                match f.severity {
                    Severity::Critical => crit += 1,
                    Severity::Major => maj += 1,
                    Severity::Minor => min += 1,
                }
            }
        }
        (crit, maj, min)
    }
}

fn expect_table(sp: Spanned<Value>, ctx: &str) -> Result<Table, LateReviewError> {
    match sp.value {
        Value::Table(t) => Ok(t),
        other => Err(LateReviewError::Schema(format!(
            "{ctx}:{}:{}: expected table, found {}",
            sp.line,
            sp.column,
            other.type_name()
        ))),
    }
}

fn require_non_empty(fields: &mut Fields, key: &str, ctx: &str) -> Result<String, LateReviewError> {
    let val = fields.require_str(key)?;
    if val.trim().is_empty() {
        return Err(fields.fail(LateReviewError::Schema(format!(
            "{ctx}.{key} must be non-empty"
        ))));
    }
    Ok(val)
}

fn require_u32(fields: &mut Fields, key: &str, ctx: &str) -> Result<u32, LateReviewError> {
    let raw = fields.require_int(key)?;
    u32::try_from(raw).map_err(|_| {
        fields.fail(LateReviewError::Schema(format!(
            "{ctx}.{key} must be a non-negative 32-bit integer, got {raw}"
        )))
    })
}

fn require_pos_u32(fields: &mut Fields, key: &str, ctx: &str) -> Result<u32, LateReviewError> {
    let v = require_u32(fields, key, ctx)?;
    if v < 1 {
        return Err(fields.fail(LateReviewError::Schema(format!(
            "{ctx}.{key} must be >= 1, got {v}"
        ))));
    }
    Ok(v)
}

fn parse_string_list(raw: Vec<Spanned<Value>>, ctx: &str) -> Result<Vec<String>, LateReviewError> {
    let mut out = Vec::with_capacity(raw.len());
    for (idx, item) in raw.into_iter().enumerate() {
        match item.value {
            Value::Str(s) if !s.trim().is_empty() => out.push(s),
            Value::Str(_) => {
                return Err(LateReviewError::Schema(format!(
                    "{ctx}[{idx}] must be a non-empty string"
                )));
            }
            other => {
                return Err(LateReviewError::Schema(format!(
                    "{ctx}[{idx}]: expected string, found {}",
                    other.type_name()
                )));
            }
        }
    }
    Ok(out)
}

fn parse_recompute_counts(tbl: Table, ctx: &str) -> Result<RecomputeCounts, LateReviewError> {
    let mut f = Fields::new(tbl, ctx);
    let count = require_u32(&mut f, "count", ctx)?;
    let mismatches = require_u32(&mut f, "mismatches", ctx)?;
    f.finish()?;
    if mismatches > count {
        return Err(LateReviewError::Schema(format!(
            "{ctx}: mismatches ({mismatches}) exceeds count ({count})"
        )));
    }
    Ok(RecomputeCounts { count, mismatches })
}

fn parse_finding(
    tbl: Table,
    ctx: &str,
    seen_finding_ids: &mut BTreeSet<String>,
) -> Result<LateFinding, LateReviewError> {
    let mut f = Fields::new(tbl, ctx);
    let id = require_non_empty(&mut f, "id", ctx)?;
    if !seen_finding_ids.insert(id.clone()) {
        return Err(f.fail(LateReviewError::Schema(format!(
            "{ctx}.id duplicate finding id `{id}`"
        ))));
    }
    let sev_raw = require_non_empty(&mut f, "severity", ctx)?;
    let Some(severity) = Severity::parse(&sev_raw) else {
        return Err(f.fail(LateReviewError::Schema(format!(
            "{ctx}.severity unknown severity `{sev_raw}`"
        ))));
    };
    let location = require_non_empty(&mut f, "location", ctx)?;
    let bead = require_non_empty(&mut f, "bead", ctx)?;
    let statement = require_non_empty(&mut f, "statement", ctx)?;
    let evidence = require_non_empty(&mut f, "evidence", ctx)?;
    let replacement = require_non_empty(&mut f, "replacement", ctx)?;
    let disp_raw = require_non_empty(&mut f, "disposition", ctx)?;
    let Some(disposition) = FindingDisposition::parse(&disp_raw) else {
        return Err(f.fail(LateReviewError::Schema(format!(
            "{ctx}.disposition unknown disposition `{disp_raw}`"
        ))));
    };
    let disposition_ref = require_non_empty(&mut f, "disposition_ref", ctx)?;
    let status_raw = require_non_empty(&mut f, "status", ctx)?;
    let Some(status) = FindingStatus::parse(&status_raw) else {
        return Err(f.fail(LateReviewError::Schema(format!(
            "{ctx}.status unknown status `{status_raw}`"
        ))));
    };
    f.finish()?;
    Ok(LateFinding {
        id,
        severity,
        location,
        bead,
        statement,
        evidence,
        replacement,
        disposition,
        disposition_ref,
        status,
    })
}

fn parse_record(
    tbl: Table,
    idx: usize,
    math_round: u32,
    coherence_round: u32,
    seen_finding_ids: &mut BTreeSet<String>,
) -> Result<MechanismRecord, LateReviewError> {
    let ctx = format!("record[{idx}]");
    let mut f = Fields::new(tbl, &ctx);
    let mechanism = require_non_empty(&mut f, "mechanism", &ctx)?;
    let subsystem = require_non_empty(&mut f, "subsystem", &ctx)?;
    let priority_rank = require_pos_u32(&mut f, "priority_rank", &ctx)?;
    let pass_raw = require_non_empty(&mut f, "pass", &ctx)?;
    let Some(pass) = ReviewPass::parse(&pass_raw) else {
        return Err(f.fail(LateReviewError::Schema(format!(
            "{ctx}.pass unknown pass `{pass_raw}`"
        ))));
    };
    let round = require_pos_u32(&mut f, "round", &ctx)?;
    let expected_round = match pass {
        ReviewPass::Math => math_round,
        ReviewPass::Coherence => coherence_round,
    };
    if round != expected_round {
        return Err(f.fail(LateReviewError::Schema(format!(
            "{ctx}.round ({round}) must equal {expected_round} for pass `{}`",
            pass.as_str()
        ))));
    }
    let beads = parse_string_list(f.require_array("beads")?, &format!("{ctx}.beads"))?;
    let gates = parse_string_list(f.require_array("gates")?, &format!("{ctx}.gates"))?;
    let reviewer_independence = require_non_empty(&mut f, "reviewer_independence", &ctx)?;
    let values_recomputed = match f.opt_table("values_recomputed")? {
        Some(vtbl) => Some(parse_recompute_counts(
            vtbl,
            &format!("{ctx}.values_recomputed"),
        )?),
        None => None,
    };
    let verdict_raw = require_non_empty(&mut f, "verdict", &ctx)?;
    let Some(verdict) = Verdict::parse(&verdict_raw) else {
        return Err(f.fail(LateReviewError::Schema(format!(
            "{ctx}.verdict unknown verdict `{verdict_raw}`"
        ))));
    };
    let raw_findings = f.opt_array("finding")?.unwrap_or_default();
    f.finish()?;

    let mut findings = Vec::with_capacity(raw_findings.len());
    for (f_idx, item) in raw_findings.into_iter().enumerate() {
        let ftbl = expect_table(item, &format!("{ctx}.finding[{f_idx}]"))?;
        findings.push(parse_finding(
            ftbl,
            &format!("{ctx}.finding[{f_idx}]"),
            seen_finding_ids,
        )?);
    }

    Ok(MechanismRecord {
        mechanism,
        subsystem,
        priority_rank,
        pass,
        round,
        beads,
        gates,
        reviewer_independence,
        values_recomputed,
        verdict,
        findings,
    })
}

/// Verify all 66 mechanisms from `N00-32` exist for BOTH passes (`math` and `coherence`),
/// with no missing, duplicate, or unknown entries and exact subsystem/gates/beads metadata.
#[must_use]
pub fn validate_sixty_six_mechanisms(lr: &LateReview) -> Vec<LateReviewViolation> {
    let mut out = Vec::new();
    let expected_by_name: BTreeMap<&str, &ExpectedMechanism> = EXPECTED_SIXTY_SIX
        .iter()
        .map(|m| (m.mechanism, m))
        .collect();

    let mut seen: BTreeMap<(ReviewPass, &str), usize> = BTreeMap::new();
    for rec in &lr.records {
        let subj = format!("{}:{}", rec.pass.as_str(), rec.mechanism);
        let count = seen.entry((rec.pass, rec.mechanism.as_str())).or_insert(0);
        *count += 1;
        if *count > 1 {
            out.push(LateReviewViolation {
                rule: RULE_MECHANISM_DUPLICATE,
                subject: subj.clone(),
                message: format!(
                    "duplicate review record for mechanism `{}` in pass `{}`",
                    rec.mechanism,
                    rec.pass.as_str()
                ),
            });
            continue;
        }

        let Some(exp) = expected_by_name.get(rec.mechanism.as_str()) else {
            out.push(LateReviewViolation {
                rule: RULE_MECHANISM_UNKNOWN,
                subject: subj,
                message: format!(
                    "mechanism `{}` is not in the canonical 66-mechanism list of N00-32",
                    rec.mechanism
                ),
            });
            continue;
        };

        if rec.subsystem != exp.subsystem {
            out.push(LateReviewViolation {
                rule: RULE_SUBSYSTEM_MISMATCH,
                subject: subj.clone(),
                message: format!(
                    "subsystem `{}` != expected `{}`",
                    rec.subsystem, exp.subsystem
                ),
            });
        }

        let exp_beads: Vec<&str> = exp.beads.to_vec();
        let got_beads: Vec<&str> = rec.beads.iter().map(String::as_str).collect();
        if got_beads != exp_beads {
            out.push(LateReviewViolation {
                rule: RULE_BEADS_MISMATCH,
                subject: subj.clone(),
                message: format!("beads {got_beads:?} != N00-32 Step 7 {exp_beads:?}"),
            });
        }

        let exp_gates: Vec<&str> = exp.gates.to_vec();
        let got_gates: Vec<&str> = rec.gates.iter().map(String::as_str).collect();
        if got_gates != exp_gates {
            out.push(LateReviewViolation {
                rule: RULE_GATES_MISMATCH,
                subject: subj.clone(),
                message: format!("gates {got_gates:?} != N00-32 Table 1 {exp_gates:?}"),
            });
        }

        if rec.reviewer_independence.trim().is_empty() {
            out.push(LateReviewViolation {
                rule: RULE_INDEPENDENCE_MISSING,
                subject: subj,
                message: "reviewer_independence statement must be non-empty".to_owned(),
            });
        }
    }

    for pass in [ReviewPass::Math, ReviewPass::Coherence] {
        for exp in EXPECTED_SIXTY_SIX {
            if !seen.contains_key(&(pass, exp.mechanism)) {
                out.push(LateReviewViolation {
                    rule: RULE_MECHANISM_MISSING,
                    subject: format!("{}:{}", pass.as_str(), exp.mechanism),
                    message: format!(
                        "missing `{}` review record for mechanism #{} `{}`",
                        pass.as_str(),
                        exp.table_idx,
                        exp.mechanism
                    ),
                });
            }
        }
    }

    out
}

/// Verify every mechanism record carries explicit `values_recomputed` counts, that every
/// mismatch is backed by a finding, that verdicts match findings/mismatches, and that every
/// finding carries a valid disposition.
#[must_use]
pub fn validate_recompute_counts(lr: &LateReview) -> Vec<LateReviewViolation> {
    let mut out = Vec::new();
    for rec in &lr.records {
        let subj = format!("{}:{}", rec.pass.as_str(), rec.mechanism);
        let Some(rc) = rec.values_recomputed else {
            out.push(LateReviewViolation {
                rule: RULE_RECOMPUTE_MISSING,
                subject: subj,
                message: format!(
                    "mechanism `{}` ({}) is missing `values_recomputed = {{ count, mismatches }}`",
                    rec.mechanism,
                    rec.pass.as_str()
                ),
            });
            continue;
        };

        if rc.count == 0 {
            out.push(LateReviewViolation {
                rule: RULE_RECOMPUTE_MISSING,
                subject: subj.clone(),
                message: format!(
                    "mechanism `{}` ({}) records zero checked/recomputed items",
                    rec.mechanism,
                    rec.pass.as_str()
                ),
            });
        }

        let finding_count = u32::try_from(rec.findings.len()).unwrap_or(u32::MAX);
        if rc.mismatches > finding_count {
            out.push(LateReviewViolation {
                rule: RULE_RECOMPUTE_MISMATCH_UNRECORDED,
                subject: subj.clone(),
                message: format!(
                    "mechanism `{}` ({}) has {} mismatch(es) but only {} finding(s) recorded",
                    rec.mechanism,
                    rec.pass.as_str(),
                    rc.mismatches,
                    finding_count
                ),
            });
        }

        let expected_verdict = if rec.findings.is_empty() && rc.mismatches == 0 {
            Verdict::Clean
        } else {
            Verdict::Findings
        };
        if rec.verdict != expected_verdict {
            out.push(LateReviewViolation {
                rule: RULE_VERDICT_INCONSISTENT,
                subject: subj.clone(),
                message: format!(
                    "verdict `{}` inconsistent with findings={} and mismatches={} (expected `{}`)",
                    rec.verdict.as_str(),
                    rec.findings.len(),
                    rc.mismatches,
                    expected_verdict.as_str()
                ),
            });
        }

        for finding in &rec.findings {
            if finding.disposition_ref.trim().is_empty() {
                out.push(LateReviewViolation {
                    rule: RULE_FINDING_DISPOSITION_INVALID,
                    subject: format!("{subj}:{}", finding.id),
                    message: format!(
                        "finding `{}` disposition `{}` requires a non-empty disposition_ref",
                        finding.id,
                        finding.disposition.as_str()
                    ),
                });
            }
            if matches!(
                finding.disposition,
                FindingDisposition::Applied | FindingDisposition::Rejected
            ) && finding.status != FindingStatus::Closed
            {
                out.push(LateReviewViolation {
                    rule: RULE_FINDING_DISPOSITION_INVALID,
                    subject: format!("{subj}:{}", finding.id),
                    message: format!(
                        "finding `{}` with disposition `{}` must have status `closed`",
                        finding.id,
                        finding.disposition.as_str()
                    ),
                });
            }
        }
    }
    out
}

/// Enforce `N00-32` AC3 & Step 6: no open `critical` finding may exist on a bead that is
/// marked ready without the `blocked-by-review` label.
#[must_use]
pub fn validate_critical_findings_block_ready(
    lr: &LateReview,
    beads: &BTreeMap<String, BeadState>,
) -> Vec<LateReviewViolation> {
    let mut out = Vec::new();
    for rec in &lr.records {
        for finding in &rec.findings {
            if finding.severity != Severity::Critical || finding.status != FindingStatus::Open {
                continue;
            }
            let mut target_keys = BTreeSet::new();
            target_keys.insert(finding.bead.as_str());
            for bk in &rec.beads {
                target_keys.insert(bk.as_str());
            }
            for bk in target_keys {
                if let Some(state) = beads.get(bk)
                    && state.is_marked_ready()
                {
                    out.push(LateReviewViolation {
                        rule: RULE_CRITICAL_ON_READY_BEAD,
                        subject: format!("{}:{bk}", finding.id),
                        message: format!(
                            "open critical finding `{}` on mechanism `{}` blocks bead `{bk}` \
                             (status `{}`), which lacks label `{BLOCKED_BY_REVIEW_LABEL}`",
                            finding.id, rec.mechanism, state.status
                        ),
                    });
                }
            }
        }
    }
    out
}

/// Cross-check that `docs/provenance/review_log.toml` records both `N00-32` rounds
/// (mathematical pass and coherence pass) with matching severity tallies.
#[must_use]
pub fn validate_against_review_log(lr: &LateReview, log: &ReviewLog) -> Vec<LateReviewViolation> {
    let mut out = Vec::new();
    for (pass, round_n) in [
        (ReviewPass::Math, lr.math_round),
        (ReviewPass::Coherence, lr.coherence_round),
    ] {
        let subj = format!("round:{round_n}");
        let Some(r) = log.round(round_n) else {
            out.push(LateReviewViolation {
                rule: RULE_ROUND_LINK_INVALID,
                subject: subj,
                message: format!(
                    "review_log.toml missing round {round_n} for N00-32 `{}` pass",
                    pass.as_str()
                ),
            });
            continue;
        };
        let combined = format!("{}\n{}\n{}\n{}", r.examined, r.by, r.findings, r.changed);
        if !combined.contains("N00-32") || !combined.contains("66") {
            out.push(LateReviewViolation {
                rule: RULE_ROUND_LINK_INVALID,
                subject: subj.clone(),
                message: format!("round {round_n} must reference `N00-32` and `66` mechanisms"),
            });
        }
        let (crit, maj, min) = lr.severity_counts(pass);
        let expected_tally = format!("{crit} critical, {maj} major, {min} minor");
        if !r.findings.contains(&expected_tally) {
            out.push(LateReviewViolation {
                rule: RULE_ROUND_LINK_INVALID,
                subject: subj,
                message: format!(
                    "round {round_n} findings must contain `{expected_tally}`, got `{}`",
                    r.findings
                ),
            });
        }
    }
    out
}

/// Load bead key -> `BeadState` (status, labels, unmet blocker count) from `.beads/issues.jsonl`
/// using `frob_core::json::admit`.
pub fn load_bead_states(repo_root: &Path) -> Result<BTreeMap<String, BeadState>, LateReviewError> {
    let path = repo_root.join(".beads/issues.jsonl");
    if !path.is_file() {
        return Ok(BTreeMap::new());
    }
    let content = fs::read_to_string(&path)
        .map_err(|e| LateReviewError::Io(format!("failed to read `{}`: {e}", path.display())))?;

    struct RawBead {
        keys: Vec<String>,
        status: String,
        labels: BTreeSet<String>,
        blocking_dep_ids: Vec<String>,
    }

    let limits = JsonLimits::default();
    let mut raw_beads: Vec<RawBead> = Vec::new();
    let mut status_by_id: BTreeMap<String, String> = BTreeMap::new();

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(adm) = json::admit(trimmed.as_bytes(), &limits) else {
            continue;
        };
        let Json::Obj(members) = adm.value() else {
            continue;
        };
        let mut id_val: Option<String> = None;
        let mut ext_ref: Option<String> = None;
        let mut title: Option<String> = None;
        let mut status: Option<String> = None;
        let mut labels = BTreeSet::new();
        let mut blocking_dep_ids = Vec::new();
        for m in members {
            match m.name.as_str() {
                "id" => {
                    if let Json::Str(s) = &m.value.value {
                        id_val = Some(s.clone());
                    }
                }
                "external_ref" => {
                    if let Json::Str(s) = &m.value.value {
                        ext_ref = Some(s.clone());
                    }
                }
                "title" => {
                    if let Json::Str(s) = &m.value.value {
                        title = Some(s.clone());
                    }
                }
                "status" => {
                    if let Json::Str(s) = &m.value.value {
                        status = Some(s.clone());
                    }
                }
                "labels" => {
                    if let Json::Arr(items) = &m.value.value {
                        for it in items {
                            if let Json::Str(l) = &it.value {
                                labels.insert(l.clone());
                            }
                        }
                    }
                }
                "dependencies" => {
                    if let Json::Arr(items) = &m.value.value {
                        for it in items {
                            if let Json::Obj(dep_fields) = &it.value {
                                let mut dep_type: Option<&str> = None;
                                let mut dep_id: Option<&str> = None;
                                for df in dep_fields {
                                    if let Json::Str(s) = &df.value.value {
                                        match df.name.as_str() {
                                            "type" => dep_type = Some(s.as_str()),
                                            "depends_on_id" => dep_id = Some(s.as_str()),
                                            _ => {}
                                        }
                                    }
                                }
                                if dep_type == Some("blocks")
                                    && let Some(target_id) = dep_id
                                {
                                    blocking_dep_ids.push(target_id.to_owned());
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let Some(st) = status else {
            continue;
        };
        let mut keys = Vec::new();
        if let Some(id) = id_val {
            status_by_id.insert(id.clone(), st.clone());
            keys.push(id);
        }
        if let Some(ext) = ext_ref
            && !ext.is_empty()
        {
            keys.push(ext);
        }
        if let Some(t) = title
            && let Some(rest) = t.strip_prefix('[')
            && let Some(end) = rest.find(']')
        {
            let key = rest[..end].trim();
            if !key.is_empty() {
                keys.push(key.to_owned());
            }
        }
        raw_beads.push(RawBead {
            keys,
            status: st,
            labels,
            blocking_dep_ids,
        });
    }

    let mut map = BTreeMap::new();
    for rb in raw_beads {
        let unmet_blockers = rb
            .blocking_dep_ids
            .iter()
            .filter(|dep_id| status_by_id.get(*dep_id).map(String::as_str) != Some("closed"))
            .count();
        for k in rb.keys {
            map.insert(
                k.clone(),
                BeadState {
                    key: k,
                    status: rb.status.clone(),
                    labels: rb.labels.clone(),
                    unmet_blockers,
                },
            );
        }
    }
    Ok(map)
}
