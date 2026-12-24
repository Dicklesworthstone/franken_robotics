#![deny(unsafe_code)]

//! Fallback exit registry validation, twenty-row rehearsal engine, milestone chains,
//! all-defaults rehearsal, and 37-bet route coverage checker (`N40-32`, §43.12, §43.2, §42.4).
//!
//! Structural property (DESIGN): for every bet that a milestone tests, the milestone has an exit
//! that does not need the bet to hold. The fallback ships under its own name, and the lost
//! capability is recorded in the exit record's `capabilities_removed` section.
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use frob_core::testkit::registry::{Control, ControlKind, ControlState, Controls, LastSeen};

use crate::bets::{BASE_BET_COUNT, BetRegister, BetRow};
use crate::controls::serialize_controls_file;
use crate::exit::query::{
    CapabilityRemovedEntry, ExitQueryError, ExitQueryOptions, ExitReport, VariantGateEntry,
    VariantRecord, query_exit_in_memory,
};
use crate::pilots::{PilotRecord, PilotRegister, PilotResult, PilotSite, PilotStatus};
use crate::register::kill::{
    KillDecision, KillMode, KillOutcome, ScopeKind, apply_decisions, due_kill_gates,
};
use crate::register::ledger;
use crate::register::milestones::MilestoneRegistry;
use crate::register::row::{Claim, Recorded, Status, parse_milestone_ord};
use crate::register::validate::{
    AdmissionFields, FallbackExitRow, GateRow, KillFields, Kind, Needs, Part, Register,
};

/// Exact number of fallback-exit rows recorded in `registries/gates.toml` (`N40-KA` R-28).
pub const EXPECTED_FALLBACK_EXIT_COUNT: usize = 20;

/// Exact total number of rehearsals (`20` row rehearsals + `1` all-defaults rehearsal; `N40-KA` R-28).
pub const EXPECTED_REHEARSAL_COUNT: usize = 21;

/// Milestones guaranteed to exit under all open-question defaults (`N40-32` §3, `N40-KA` R-28).
pub const ALL_DEFAULTS_MILESTONES: &[&str] = &["M0", "M1", "M2", "M3", "M4", "M5", "M7"];

/// Diagnostic reason emitted when a device-only gate blocks M2 under the no-GPU variant (`N40-CX` RC-49).
pub const REASON_DEVICE_ONLY_GATE_IN_M2: &str = "device-only-gate-in-m2";

/// Diagnostic reason emitted when a fallback exit is attempted without recording its decision (`N40-CX` RC-50).
pub const REASON_FALLBACK_EXIT_WITHOUT_DECISION: &str = "fallback-exit-without-decision";

/// Diagnostic reason emitted when a kill decision omits its cited receipt (`N40-CX` RC-13, `N40-03`).
pub const REASON_KILL_DECISION_WITHOUT_RECEIPT: &str = "kill-decision-without-receipt";

/// Synthetic exit candidate commit used during D0 rehearsals.
pub const REHEARSAL_COMMIT: &str = "0000000000000000000000000000000000000001";

/// Synthetic resolving measurement receipt hash used during D0 rehearsals.
pub const REHEARSAL_RECEIPT: &str =
    "blake3:1111111111111111111111111111111111111111111111111111111111111111";

/// Synthetic date used during D0 rehearsals.
const REHEARSAL_DATE: &str = "2026-12-15";

/// Fresh-context recording session (distinct from implementer session to satisfy RC-03).
const REHEARSAL_RECORDER: &str = "rehearsal-reviewer";

/// Implementer session (distinct from recording session to satisfy RC-03).
const REHEARSAL_IMPLEMENTER: &str = "rehearsal-implementer";

/// Synthetic resolving ADR path for baseline `not-fired` kill decisions during rehearsals.
const REHEARSAL_HELD_ADR: &str = "docs/adr/rehearsal-not-fired.md";

/// Closed list of M2 device-only gates under the `N40-33` no-GPU variant (`m2-no-gpu`).
///
/// Any gate added to M2 later with device-only tiers (`cuda`/`metal`, no CPU tier) that is NOT
/// listed here will fail `m2_no_gpu` with `device-only-gate-in-m2` (`RC-49`).
pub const M2_NO_GPU_VARIANT_GATES: &[(&str, &str)] = &[
    (
        "GATE-CHRON-04",
        "Device part of the chunk protocol: no admitted, ratified device",
    ),
    (
        "GATE-SPARK-02",
        "CPU against each device: no admitted, ratified device",
    ),
    (
        "GATE-SPARK-03",
        "CUDA throughput rows: no admitted, ratified device",
    ),
    (
        "GATE-SPARK-04",
        "Metal throughput rows: no admitted, ratified device",
    ),
    (
        "GATE-SPARK-05",
        "Device batch parity/throughput: no admitted, ratified device",
    ),
    (
        "GATE-SPARK-06",
        "Device faults and memory: no admitted, ratified device",
    ),
    (
        "GATE-SPARK-09",
        "Strict placement of device kernels: no admitted, ratified device",
    ),
    (
        "GATE-SPARK-10",
        "Captured graphs and mixed batches on a device: no admitted, ratified device",
    ),
    (
        "GATE-SPARK-11",
        "Device memory and graph captures: no admitted, ratified device",
    ),
    (
        "GATE-SPARK-12",
        "Device snapshot reads: no admitted, ratified device",
    ),
    (
        "GATE-SPARK-16",
        "Class D3 device placement pairs: no admitted, ratified device",
    ),
    (
        "GATE-SPARK-20",
        "Scaling on two GPU cards: no admitted, ratified device",
    ),
    (
        "GATE-CORTEX-02",
        "On-device backward kernels: no admitted, ratified device",
    ),
    (
        "GATE-CORTEX-05",
        "Training time on one RTX 4090: no admitted, ratified device",
    ),
    (
        "GATE-CORTEX-08",
        "Two-shard device updates: no admitted, ratified device",
    ),
    (
        "GATE-KIN-08",
        "Mixed-cohort queue throughput on CUDA and Metal: no admitted, ratified device",
    ),
    (
        "GATE-FID-07",
        "GPU world-second background referee share: no admitted, ratified device",
    ),
];

/// Device-only gate at M3 excluded when carrying the `m2-no-gpu` variant into M3 (`N40-32` Considerations).
pub const M3_NO_GPU_INHERITED_GATES: &[(&str, &str)] = &[(
    "GATE-TETHER-09",
    "Device-tier replay rows: inherited m2-no-gpu variant (CPU-first M3 partial gate)",
)];

/// Closed list of M4 gates excluded under the `N40-34` no-family-policy variant (`m4-no-family-policy`).
pub const M4_NO_FAMILY_VARIANT_GATES: &[(&str, &str)] = &[(
    "GATE-CORTEX-11",
    "Family policy return/adaptation gate: OPEN-CORTEX-1 default or KILL-FAMILY fired (no family policy)",
)];

/// The seven printed limits of the all-defaults product (`N40-32` §3, `N40-KA` R-29).
pub const ALL_DEFAULTS_LIMITS: &[(&str, &str, &str)] = &[
    (
        "OPEN-SPARK-1",
        "CPU-first studio with exploratory GPU results",
        "exploratory GPU results; no device Performance or Parity claim",
    ),
    (
        "OPEN-CORTEX-1",
        "Specialists with inheritance; default compute envelope; no pretraining",
        "no family policy; NS-19 not demonstrated",
    ),
    (
        "KILL-RANK",
        "Cheap rungs that discard only; no rank-agreement experiment above default envelope",
        "cheap rungs that only discard",
    ),
    (
        "OPEN-ARENA-1",
        "Generic cards and assumed norms; comparator-only SMT; adapter for the test only",
        "generic cards and assumed norms",
    ),
    (
        "OPEN-GAUNT-1",
        "`reality: no-claim`, recorded as the state (pinned incumbent CPU engine as adjudicator)",
        "no Reality claim",
    ),
    (
        "OPEN-PROG-2",
        "Fresh-context partial and full ten-fold gate labelled `self-adjudicated`",
        "ten-fold ratio labelled `self-adjudicated` (not independently accepted)",
    ),
    (
        "OPEN-PROG-1",
        "Private repository distribution posture",
        "private repository",
    ),
];

/// Closed enumeration of the twenty fallback-exit rows (`N40-32` §1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FallbackRowId {
    M0Bet04Worker,
    M0McpSocketThenCli,
    M1FoundationFails,
    M1Bet19ConventionalProgram,
    M2NoGpu,
    M2Bet18Templates,
    M2Bet09Metal,
    M2Bet34StrictAdjudicator,
    M3Bet06Baselines,
    M3Bet21FixedN,
    M3Bet2223SearchAttribution,
    M3NoNeutralParty,
    M4NoFamilyPolicy,
    M4Bet17LowRank,
    M4Bet20Regions,
    M5Bet11Certificates,
    M5Bet28NoData,
    M5Bet29Structure,
    M7Bet13UnderTen,
    M7Bet14Tie,
}

impl FallbackRowId {
    /// All twenty row identifiers in canonical table order.
    pub const ALL: &'static [Self] = &[
        Self::M0Bet04Worker,
        Self::M0McpSocketThenCli,
        Self::M1FoundationFails,
        Self::M1Bet19ConventionalProgram,
        Self::M2NoGpu,
        Self::M2Bet18Templates,
        Self::M2Bet09Metal,
        Self::M2Bet34StrictAdjudicator,
        Self::M3Bet06Baselines,
        Self::M3Bet21FixedN,
        Self::M3Bet2223SearchAttribution,
        Self::M3NoNeutralParty,
        Self::M4NoFamilyPolicy,
        Self::M4Bet17LowRank,
        Self::M4Bet20Regions,
        Self::M5Bet11Certificates,
        Self::M5Bet28NoData,
        Self::M5Bet29Structure,
        Self::M7Bet13UnderTen,
        Self::M7Bet14Tie,
    ];

    /// Stable slug matching the required unit test name (`N40-32` Test plan).
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::M0Bet04Worker => "m0_bet04_worker",
            Self::M0McpSocketThenCli => "m0_mcp_socket_then_cli",
            Self::M1FoundationFails => "m1_foundation_fails",
            Self::M1Bet19ConventionalProgram => "m1_bet19_conventional_program",
            Self::M2NoGpu => "m2_no_gpu",
            Self::M2Bet18Templates => "m2_bet18_templates",
            Self::M2Bet09Metal => "m2_bet09_metal",
            Self::M2Bet34StrictAdjudicator => "m2_bet34_strict_adjudicator",
            Self::M3Bet06Baselines => "m3_bet06_baselines",
            Self::M3Bet21FixedN => "m3_bet21_fixed_n",
            Self::M3Bet2223SearchAttribution => "m3_bet22_23_search_attribution",
            Self::M3NoNeutralParty => "m3_no_neutral_party",
            Self::M4NoFamilyPolicy => "m4_no_family_policy",
            Self::M4Bet17LowRank => "m4_bet17_low_rank",
            Self::M4Bet20Regions => "m4_bet20_regions",
            Self::M5Bet11Certificates => "m5_bet11_certificates",
            Self::M5Bet28NoData => "m5_bet28_no_data",
            Self::M5Bet29Structure => "m5_bet29_structure",
            Self::M7Bet13UnderTen => "m7_bet13_under_ten",
            Self::M7Bet14Tie => "m7_bet14_tie",
        }
    }

    /// Zero-based index in the 20-row `[[fallback_exit]]` table.
    #[must_use]
    pub const fn table_index(self) -> usize {
        match self {
            Self::M0Bet04Worker => 0,
            Self::M0McpSocketThenCli => 1,
            Self::M1FoundationFails => 2,
            Self::M1Bet19ConventionalProgram => 3,
            Self::M2NoGpu => 4,
            Self::M2Bet18Templates => 5,
            Self::M2Bet09Metal => 6,
            Self::M2Bet34StrictAdjudicator => 7,
            Self::M3Bet06Baselines => 8,
            Self::M3Bet21FixedN => 9,
            Self::M3Bet2223SearchAttribution => 10,
            Self::M3NoNeutralParty => 11,
            Self::M4NoFamilyPolicy => 12,
            Self::M4Bet17LowRank => 13,
            Self::M4Bet20Regions => 14,
            Self::M5Bet11Certificates => 15,
            Self::M5Bet28NoData => 16,
            Self::M5Bet29Structure => 17,
            Self::M7Bet13UnderTen => 18,
            Self::M7Bet14Tie => 19,
        }
    }

    /// Canonical `FallbackExitRow` specification matching `N40-32` §1 verbatim.
    #[must_use]
    pub fn canonical_row(self) -> FallbackExitRow {
        let (milestone, failure, kill_gates, exit_with, lost): (&str, &str, &[&str], &str, &str) =
            match self {
                Self::M0Bet04Worker => (
                    "M0",
                    "BET-04: FrankenSim is consumable by path",
                    &["KILL-FSIM"],
                    "The worker process; the lift only if that fails",
                    "In-process referee; job latency of the worker",
                ),
                Self::M0McpSocketThenCli => (
                    "M0",
                    "INT-FMCP-01 cannot pass within the M0 budget after FD-FMCP-01 and FD-ASUP-01 have been attempted",
                    &["KILL-MCP"],
                    "`frob-mcp` as its own workspace over a local socket to `frobd`; then the CLI, which is complete on its own",
                    "In-process MCP; then the MCP surface",
                ),
                Self::M1FoundationFails => (
                    "M1",
                    "A symbolic, proof or GPU foundation fails admission",
                    &["record:failed-admission"],
                    "The same M1: it needs FrankenSim, asupersync and FrankenSQLite only",
                    "Kernel certificates at M1; nothing of the mission slice",
                ),
                Self::M1Bet19ConventionalProgram => (
                    "M1",
                    "BET-19 on the first slice: a conventional program answers the docking query as well",
                    &["KILL-AUGUR-TIE"],
                    "That program behind the same verbs, schema and checker",
                    "The claim of exclusive expressivity on that family",
                ),
                Self::M2NoGpu => (
                    "M2",
                    "OPEN-SPARK-1 unratified, or both device families fail",
                    &["variant:m2-no-gpu"],
                    "The no-GPU variant",
                    "Device Performance and Parity claims; NS-10; device halves of NS-02, NS-14",
                ),
                Self::M2Bet18Templates => (
                    "M2",
                    "BET-18: mixed batches lose",
                    &["KILL-PHYLUM", "KILL-BUCKET"],
                    "Per-family templates with per-world parameter variants",
                    "Mixed-topology cohorts as the engine",
                ),
                Self::M2Bet09Metal => (
                    "M2",
                    "BET-09: Metal is not a rollout tier",
                    &["KILL-METAL"],
                    "CUDA trains; the Mac keeps the world bank, proof, replay and `batch-cpu`",
                    "Training on the Mac's GPU",
                ),
                Self::M2Bet34StrictAdjudicator => (
                    "M2",
                    "BET-34: the referee covers too little",
                    &["GATE-FID-03", "KILL-SHADOW"],
                    "The `strict` profile as named adjudicator, with results that say so",
                    "Referee adjudication for the uncovered classes",
                ),
                Self::M3Bet06Baselines => (
                    "M3",
                    "BET-06: baselines fail on many morphologies",
                    &["KILL-BASELINE"],
                    "The sampling fallback and training for the classes that fail",
                    "Baseline synthesis for those classes",
                ),
                Self::M3Bet21FixedN => (
                    "M3",
                    "BET-21: the blinded lane does not hold its error rate",
                    &["consequence:BET-21"],
                    "Fixed-n exact confirmation with a cap on submissions",
                    "The word \"qualified\"; adaptive resubmission",
                ),
                Self::M3Bet2223SearchAttribution => (
                    "M3",
                    "BET-22, BET-23: adversarial search or attribution underperforms",
                    &["KILL-NEMESIS", "KILL-MCW", "KILL-AUTOPSY"],
                    "Randomization with shrinking and the guard; single-factor re-runs",
                    "Search methods; coalitions and Shapley summaries",
                ),
                Self::M3NoNeutralParty => (
                    "M3",
                    "No neutral party is named (OPEN-PROG-2)",
                    &["OPEN-PROG-2"],
                    "A partial gate labelled `self-adjudicated`",
                    "The words \"independently accepted\"",
                ),
                Self::M4NoFamilyPolicy => (
                    "M4",
                    "BET-15, or no compute envelope (OPEN-CORTEX-1)",
                    &[
                        "KILL-FAMILY",
                        "OPEN-CORTEX-1",
                        "variant:m4-no-family-policy",
                    ],
                    "The variant with no family policy",
                    "Family policies; NS-19",
                ),
                Self::M4Bet17LowRank => (
                    "M4",
                    "BET-17: rank agreement is low",
                    &["KILL-RANK", "KILL-LADDER"],
                    "Cheap rungs that discard only; the fixed halving table",
                    "Selection by cheap rungs; calibrated allocation",
                ),
                Self::M4Bet20Regions => (
                    "M4",
                    "BET-20: region certificates decide too little",
                    &["KILL-AUGUR-REGION"],
                    "Dual witnesses, monotone bounds and sampled coverage labelled `Estimated`",
                    "Region certificates",
                ),
                Self::M5Bet11Certificates => (
                    "M5",
                    "BET-11: certificate coverage is unaffordable",
                    &["KILL-LEMMA"],
                    "Exact-rational randomized tests recorded as `Tested`",
                    "The word \"certificate\" in kernel manifests",
                ),
                Self::M5Bet28NoData => (
                    "M5",
                    "BET-28, or no data arrives",
                    &["KILL-BAND", "OPEN-GAUNT-1", "OPEN-GROUND-2"],
                    "`reality: no-claim`, recorded as the state",
                    "Reality bands",
                ),
                Self::M5Bet29Structure => (
                    "M5",
                    "BET-29: generative structure saves too little",
                    &["KILL-TOPOPT"],
                    "Beam sizing and the structural margin analysis",
                    "Three-dimensional topology optimization",
                ),
                Self::M7Bet13UnderTen => (
                    "M7",
                    "BET-13: the ratio is under ten",
                    &["KILL-TENFOLD-SPEED"],
                    "The measured ratio, published per stratum with the wording BET-13 fixes",
                    "The word \"ten-fold\" for that stratum",
                ),
                Self::M7Bet14Tie => (
                    "M7",
                    "BET-14: the composed incumbent ties",
                    &["KILL-TENFOLD-TIE"],
                    "The layer over that engine for the stratum, and a report that says so",
                    "The claim that the mechanisms need this engine, for that stratum",
                ),
            };
        FallbackExitRow {
            milestone: milestone.to_owned(),
            failure: failure.to_owned(),
            kill_gates: kill_gates.iter().map(|s| (*s).to_owned()).collect(),
            exit_with: exit_with.to_owned(),
            lost: lost.to_owned(),
        }
    }
}

/// Return all twenty canonical `[[fallback_exit]]` rows in table order.
#[must_use]
pub fn canonical_fallback_exit_rows() -> Vec<FallbackExitRow> {
    FallbackRowId::ALL
        .iter()
        .map(|id| id.canonical_row())
        .collect()
}

/// Verify that `register.fallback_exits` contains the exact twenty rows matching the
/// first three columns (`milestone`, `failure`, `exit_with`), `kill_gates`, and `lost`
/// of `N40-32` §1, and that every referenced `KILL-*` / `GATE-*` / `INT-*` gate exists
/// in `register.gates`.
pub fn validate_fallback_exit_table(register: &Register) -> Result<(), Vec<String>> {
    let expected = canonical_fallback_exit_rows();
    let live_kill_ids: BTreeSet<&str> = register
        .gates
        .iter()
        .filter(|g| matches!(g.kind, Some(Kind::Kill)))
        .map(|g| g.id.as_str())
        .collect();
    let live_gate_ids: BTreeSet<&str> = register.gates.iter().map(|g| g.id.as_str()).collect();
    let mut errs = Vec::new();
    if register.fallback_exits.len() != expected.len() {
        errs.push(format!(
            "expected {} [[fallback_exit]] rows, found {}",
            expected.len(),
            register.fallback_exits.len()
        ));
    }
    for (idx, exp) in expected.iter().enumerate() {
        let Some(actual) = register.fallback_exits.get(idx) else {
            errs.push(format!(
                "missing [[fallback_exit]] row[{idx}] ({} / {})",
                exp.milestone, exp.failure
            ));
            continue;
        };
        if actual.milestone != exp.milestone {
            errs.push(format!(
                "row[{idx}] milestone mismatch: expected `{}`, found `{}`",
                exp.milestone, actual.milestone
            ));
        }
        if actual.failure != exp.failure {
            errs.push(format!(
                "row[{idx}] failure mismatch: expected `{}`, found `{}`",
                exp.failure, actual.failure
            ));
        }
        if actual.exit_with != exp.exit_with {
            errs.push(format!(
                "row[{idx}] exit_with mismatch: expected `{}`, found `{}`",
                exp.exit_with, actual.exit_with
            ));
        }
        if actual.kill_gates != exp.kill_gates {
            errs.push(format!(
                "row[{idx}] kill_gates mismatch: expected {:?}, found {:?}",
                exp.kill_gates, actual.kill_gates
            ));
        }
        if actual.lost != exp.lost {
            errs.push(format!(
                "row[{idx}] lost mismatch: expected `{}`, found `{}`",
                exp.lost, actual.lost
            ));
        }
        for gate_ref in &actual.kill_gates {
            if gate_ref.starts_with("KILL-") {
                if !live_kill_ids.contains(gate_ref.as_str()) {
                    errs.push(format!(
                        "row[{idx}] references missing kill gate `{gate_ref}`"
                    ));
                }
            } else if (gate_ref.starts_with("GATE-") || gate_ref.starts_with("INT-"))
                && !live_gate_ids.contains(gate_ref.as_str())
            {
                errs.push(format!("row[{idx}] references missing gate `{gate_ref}`"));
            }
        }
    }
    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

/// Map a `KILL-*` identifier to its owning fallback-ledger bead (`N40-23`..`N40-29`) using
/// the single authoritative ledger seed tables under `register::ledger`.
#[must_use]
pub fn ledger_group_for_kill(kill_id: &str) -> Option<&'static str> {
    if ledger::foundations::SEEDS.iter().any(|s| s.id == kill_id)
        || ledger::foundations::INTRODUCED
            .iter()
            .any(|s| s.id == kill_id)
    {
        return Some("N40-23");
    }
    if ledger::body::SEEDS.iter().any(|s| s.id == kill_id)
        || ledger::body::INTRODUCED.iter().any(|s| s.id == kill_id)
    {
        return Some("N40-24");
    }
    if ledger::mind1::SEEDS.iter().any(|s| s.id == kill_id) {
        return Some("N40-25");
    }
    if ledger::mind2::SEEDS.iter().any(|s| s.id == kill_id)
        || ledger::mind2::INTRODUCED.iter().any(|s| s.id == kill_id)
    {
        return Some("N40-26");
    }
    if ledger::record::SEEDS.iter().any(|s| s.id == kill_id) {
        return Some("N40-27");
    }
    if ledger::tenfold::SEEDS.iter().any(|s| s.id == kill_id) {
        return Some("N40-28");
    }
    if ledger::late::SEEDS.iter().any(|s| s.id == kill_id) {
        return Some("N40-29");
    }
    None
}

/// True if `ledger_bead` belongs to the M0 fallback ledger groups (`N40-23`, `N40-27`).
#[must_use]
pub fn is_m0_ledger_group(ledger_bead: &str) -> bool {
    matches!(ledger_bead, "N40-23" | "N40-27")
}

/// Return a clone of `register` keeping ONLY the M0 kill-ledger groups (`N40-23`, `N40-27`),
/// simulating the pre-M1 state before `N40-24`..`N40-26`, `N40-28`, `N40-29` land.
#[must_use]
pub fn strip_m1_ledger_groups(register: &Register) -> Register {
    let mut out = register.clone();
    out.gates.retain(|g| {
        if !g.is_kill() {
            return true;
        }
        ledger_group_for_kill(&g.id).is_some_and(is_m0_ledger_group)
    });
    out
}

// The same site may be written as a bare name or qualified by a tier.
// Compare the whole site so a prefix such as "host" cannot hide an RC-49 blocker.
fn tier_site(tier: &str) -> &str {
    let site = tier.split_once(':').map_or(tier, |(_, site)| site).trim();
    site.strip_prefix('@').unwrap_or(site)
}

/// True if a tier token targets a GPU/device backend (`cuda`, `metal` or `gpu`).
#[must_use]
pub fn is_device_tier_token(tier: &str) -> bool {
    let site = tier_site(tier);
    ["cuda", "metal", "gpu"]
        .iter()
        .any(|name| site.eq_ignore_ascii_case(name))
}

/// True if a tier token targets a CPU backend, including the two batch CPU profiles.
#[must_use]
pub fn is_cpu_tier_token(tier: &str) -> bool {
    let site = tier_site(tier);
    ["host", "referee", "strict", "lockstep", "batch-cpu"]
        .iter()
        .any(|name| site.eq_ignore_ascii_case(name))
}

/// True if `g` declares one or more device tiers and ZERO CPU tiers (cannot pass without a GPU).
#[must_use]
pub fn is_device_only_gate(g: &GateRow) -> bool {
    let has_device = g.tier.iter().any(|t| is_device_tier_token(t));
    let has_cpu = g.tier.iter().any(|t| is_cpu_tier_token(t));
    has_device && !has_cpu
}

/// Fixture `VariantRecord` for the `N40-33` M2 no-GPU variant (or loads committed
/// `registries/variants/m2-no-gpu.toml` under `root` once `N40-33` commits it).
#[must_use]
pub fn load_or_fixture_m2_no_gpu_variant(root: Option<&Path>) -> VariantRecord {
    if let Some(r) = root {
        let p = r.join("registries/variants/m2-no-gpu.toml");
        if p.is_file()
            && let Ok(v) = VariantRecord::load(&p)
        {
            return v;
        }
    }
    let mut gates: Vec<VariantGateEntry> = M2_NO_GPU_VARIANT_GATES
        .iter()
        .map(|(id, reason)| VariantGateEntry {
            gate_id: (*id).to_owned(),
            reason: (*reason).to_owned(),
        })
        .collect();
    gates.sort();
    VariantRecord {
        id: "m2-no-gpu".to_owned(),
        name: "The no-GPU variant".to_owned(),
        milestone: "M2".to_owned(),
        adr: "docs/adr/ADR-VARIANT-M2-NO-GPU.md".to_owned(),
        gates,
    }
}

/// Fixture `VariantRecord` for the `N40-34` M4 no-family-policy variant (or loads committed
/// `registries/variants/m4-no-family-policy.toml` under `root` once `N40-34` commits it).
#[must_use]
pub fn load_or_fixture_m4_no_family_variant(root: Option<&Path>) -> VariantRecord {
    if let Some(r) = root {
        let p = r.join("registries/variants/m4-no-family-policy.toml");
        if p.is_file()
            && let Ok(v) = VariantRecord::load(&p)
        {
            return v;
        }
    }
    let mut gates: Vec<VariantGateEntry> = M4_NO_FAMILY_VARIANT_GATES
        .iter()
        .map(|(id, reason)| VariantGateEntry {
            gate_id: (*id).to_owned(),
            reason: (*reason).to_owned(),
        })
        .collect();
    gates.sort();
    VariantRecord {
        id: "m4-no-family-policy".to_owned(),
        name: "The variant with no family policy".to_owned(),
        milestone: "M4".to_owned(),
        adr: "docs/adr/ADR-VARIANT-M4-NO-FAMILY-POLICY.md".to_owned(),
        gates,
    }
}

fn m3_inherited_no_gpu_variant() -> VariantRecord {
    let mut gates: Vec<VariantGateEntry> = M3_NO_GPU_INHERITED_GATES
        .iter()
        .map(|(id, reason)| VariantGateEntry {
            gate_id: (*id).to_owned(),
            reason: (*reason).to_owned(),
        })
        .collect();
    gates.sort();
    VariantRecord {
        id: "m3-inherited-no-gpu".to_owned(),
        name: "The no-GPU variant (inherited at M3)".to_owned(),
        milestone: "M3".to_owned(),
        adr: "docs/adr/ADR-VARIANT-M2-NO-GPU.md".to_owned(),
        gates,
    }
}

fn m1_failed_admission_variant() -> VariantRecord {
    VariantRecord {
        id: "m1-failed-admission".to_owned(),
        name: "The same M1: it needs FrankenSim, asupersync and FrankenSQLite only".to_owned(),
        milestone: "M1".to_owned(),
        adr: "docs/adr/ADR-M1-FAILED-ADMISSION.md".to_owned(),
        gates: vec![VariantGateEntry {
            gate_id: "GATE-LEMMA-03".to_owned(),
            reason: "Symbolic/proof/GPU foundation failed admission; kernel certificates deferred past M1"
                .to_owned(),
        }],
    }
}

fn m3_bet21_fixed_n_variant() -> VariantRecord {
    VariantRecord {
        id: "m3-bet21-fixed-n".to_owned(),
        name: "Fixed-n exact confirmation with a cap on submissions".to_owned(),
        milestone: "M3".to_owned(),
        adr: "docs/adr/ADR-BET-21-FIXED-N.md".to_owned(),
        gates: vec![VariantGateEntry {
            gate_id: "GATE-QUAL-01".to_owned(),
            reason: "Written consequence of BET-21: blinded adaptive lane replaced by fixed-n confirmation with submission cap"
                .to_owned(),
        }],
    }
}

fn m3_open_prog2_self_adjudicated_variant() -> VariantRecord {
    VariantRecord {
        id: "m3-open-prog-2-self-adjudicated".to_owned(),
        name: "A partial gate labelled `self-adjudicated`".to_owned(),
        milestone: "M3".to_owned(),
        adr: "docs/adr/ADR-OPEN-PROG-2-DEFAULT.md".to_owned(),
        gates: vec![VariantGateEntry {
            gate_id: "GATE-TENFOLD-11".to_owned(),
            reason: "Default ADR of OPEN-PROG-2: fresh-context self-adjudicated partial gate (no neutral party named)"
                .to_owned(),
        }],
    }
}

/// Complete outcome of rehearsing one `[[fallback_exit]]` row (`N40-32` §2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RehearsalOutcome {
    pub row_id: String,
    pub milestone: String,
    pub row: FallbackExitRow,
    pub gates_failed: Vec<String>,
    pub decisions_recorded: Vec<String>,
    /// Ledger groups synthesized because their committed kill rows were absent (e.g. `["N40-24"]`).
    pub pending_groups: Vec<String>,
    /// Step 4 exit report (with the kill decision / variant / default ADR recorded).
    pub with_decision: ExitReport,
    /// Step 5 control exit report (same failure WITHOUT recording the decision or variant).
    pub without_decision: ExitReport,
    /// Blocking device-only gates at M2 not listed in the no-GPU variant (`RC-49`).
    pub device_only_m2_blockers: Vec<String>,
    /// Diagnostic reason if Step 4 failed (`device-only-gate-in-m2`, `kill-decision-without-receipt`, etc.).
    pub diagnostic_reason: Option<String>,
}

impl RehearsalOutcome {
    /// True if Step 4 returned `exit-ready` and Step 5 returned `not-ready`, and Step 4's
    /// `capabilities_removed` names both `row.exit_with` and `row.lost`.
    #[must_use]
    pub fn passed(&self) -> bool {
        self.with_decision.is_exit_ready()
            && !self.without_decision.is_exit_ready()
            && self.with_decision.capabilities_removed.iter().any(|c| {
                c.fallback.contains(&self.row.exit_with) && c.lost.contains(&self.row.lost)
            })
    }

    /// Pending status tags formatted as `pending: <bead>` (empty once all ledger groups are committed).
    #[must_use]
    pub fn pending_labels(&self) -> Vec<String> {
        self.pending_groups
            .iter()
            .map(|g| format!("pending: {g}"))
            .collect()
    }
}

/// Synthetic passing register context for one milestone exit rehearsal.
struct SyntheticPassingEnv {
    register: Register,
    controls: Controls,
    pilots: PilotRegister,
    live_evidence: BTreeSet<String>,
    live_adrs: BTreeSet<String>,
    ancestor_commits: BTreeSet<String>,
}

fn synthetic_pass_part(milestone: &str, scope: Option<String>) -> Part {
    Part {
        milestone: milestone.to_owned(),
        scope,
        status: Status::Pass,
        measured: "rehearsal-measured: 1.000 (meets threshold)".to_owned(),
        commit: REHEARSAL_COMMIT.to_owned(),
        command: "cargo test -p frob-conformance --test fallback_exits".to_owned(),
        receipt: REHEARSAL_RECEIPT.to_owned(),
        fingerprint: "host-rehearsal-d0".to_owned(),
        seed: "0".to_owned(),
        evidence: vec![REHEARSAL_RECEIPT.to_owned()],
        recorded: Recorded {
            date: REHEARSAL_DATE.to_owned(),
            session: REHEARSAL_RECORDER.to_owned(),
            implemented_by: REHEARSAL_IMPLEMENTER.to_owned(),
        },
        detail: None,
        kill_gate: None,
        fallback: None,
        open_question: None,
    }
}

fn synthetic_fail_part(milestone: &str, scope: Option<String>) -> Part {
    Part {
        milestone: milestone.to_owned(),
        scope,
        status: Status::Fail,
        measured: "rehearsal-measured: 0.000 (planted failure)".to_owned(),
        commit: REHEARSAL_COMMIT.to_owned(),
        command: "cargo test -p frob-conformance --test fallback_exits".to_owned(),
        receipt: REHEARSAL_RECEIPT.to_owned(),
        fingerprint: "host-rehearsal-d0".to_owned(),
        seed: "0".to_owned(),
        evidence: vec![REHEARSAL_RECEIPT.to_owned()],
        recorded: Recorded {
            date: REHEARSAL_DATE.to_owned(),
            session: REHEARSAL_RECORDER.to_owned(),
            implemented_by: REHEARSAL_IMPLEMENTER.to_owned(),
        },
        detail: None,
        kill_gate: None,
        fallback: None,
        open_question: None,
    }
}

fn synthetic_not_run_part(milestone: &str, scope: Option<String>) -> Part {
    Part {
        milestone: milestone.to_owned(),
        scope,
        status: Status::NotRun,
        measured: String::new(),
        commit: String::new(),
        command: String::new(),
        receipt: String::new(),
        fingerprint: String::new(),
        seed: String::new(),
        evidence: Vec::new(),
        recorded: Recorded::default(),
        detail: None,
        kill_gate: None,
        fallback: None,
        open_question: None,
    }
}

fn synthetic_kill_decision(
    outcome: KillOutcome,
    adr: &str,
    exit_ms: &str,
    scope: Option<String>,
    include_receipt: bool,
) -> KillDecision {
    KillDecision {
        outcome,
        adr: adr.to_owned(),
        date: REHEARSAL_DATE.to_owned(),
        session: REHEARSAL_RECORDER.to_owned(),
        receipts: if include_receipt {
            vec![REHEARSAL_RECEIPT.to_owned()]
        } else {
            Vec::new()
        },
        exit: Some(exit_ms.to_owned()),
        scope,
        reading: None,
        deferred_to: None,
        reason: None,
        fallback_form: None,
    }
}

fn synthetic_pilot_result() -> PilotResult {
    PilotResult {
        date: REHEARSAL_DATE.to_owned(),
        ledger_seq: Some("rehearsal-001".to_owned()),
        protocol_blake3: "2222222222222222222222222222222222222222222222222222222222222222"
            .to_owned(),
        site: PilotSite::Host,
        environment: "rehearsal-host".to_owned(),
        commands: vec!["cargo test -p frob-conformance --test fallback_exits".to_owned()],
        values: Vec::new(),
        verdict: PilotStatus::FalsifierRejected,
        limits: Vec::new(),
        receipt: REHEARSAL_RECEIPT.to_owned(),
        synthetic: true,
        decisive_note: None,
        bead: Some("N40-32".to_owned()),
        commit: Some(REHEARSAL_COMMIT.to_owned()),
        hardware_fingerprint: Some("host-rehearsal-d0".to_owned()),
        seed: Some("0".to_owned()),
        archive_digest: None,
        archive_revision: None,
    }
}

fn build_synthetic_passing_env(
    base_register: &Register,
    milestone: &str,
    base_controls: &Controls,
    base_pilots: Option<&PilotRegister>,
) -> SyntheticPassingEnv {
    let mut register = base_register.clone();
    if register.fallback_exits.is_empty() {
        register.fallback_exits = canonical_fallback_exit_rows();
    }

    let exit_ord = parse_milestone_ord(milestone).unwrap_or(0);

    // Index existing controls and compute next numeric NC- ID for gates without controls yet.
    let mut ctrl_map: BTreeMap<u64, Control> = BTreeMap::new();
    let mut id_to_num: BTreeMap<String, u64> = BTreeMap::new();
    let mut max_nc_num: u64 = 0;
    for c in base_controls.all() {
        if let Some(num) = c.id.strip_prefix("NC-").and_then(|s| s.parse::<u64>().ok()) {
            max_nc_num = max_nc_num.max(num);
            id_to_num.insert(c.id.clone(), num);
            let mut cloned = c.clone();
            cloned.state = ControlState::Runnable;
            cloned.due = None;
            cloned.last_seen = Some(LastSeen {
                caught: true,
                session: REHEARSAL_RECORDER.to_owned(),
                date: REHEARSAL_DATE.to_owned(),
            });
            ctrl_map.insert(num, cloned);
        }
    }
    let mut next_nc_num = max_nc_num.max(90_000) + 1;

    let mut needed_pilot_ids: BTreeSet<String> = BTreeSet::new();

    // Mark every due non-kill part at `milestone` as `Pass` with caught controls.
    for g in &mut register.gates {
        if g.is_kill() {
            continue;
        }
        let mut is_due = false;
        let has_part_at_ms = g.parts.iter().any(|p| p.milestone == milestone);
        let earliest_ord = g
            .parts
            .iter()
            .filter_map(|p| parse_milestone_ord(&p.milestone))
            .min()
            .or_else(|| g.milestone.as_deref().and_then(parse_milestone_ord));
        let recurring_due = g.recurring && earliest_ord.is_some_and(|o| exit_ord >= o);

        if has_part_at_ms {
            is_due = true;
            for p in &mut g.parts {
                if p.milestone == milestone {
                    if let Some(pid) = p.pilot_scope_id() {
                        needed_pilot_ids.insert(pid.to_owned());
                    } else {
                        *p = synthetic_pass_part(milestone, p.scope.clone());
                    }
                }
            }
        } else if recurring_due || (g.parts.is_empty() && g.milestone.as_deref() == Some(milestone))
        {
            is_due = true;
            g.parts.push(synthetic_pass_part(milestone, None));
        }

        if is_due && g.blocks_exit {
            // Ensure every control listed on `g` exists in `ctrl_map` and is runnable/caught.
            let mut has_runnable = false;
            for cid in &g.controls {
                if let Some(&num) = id_to_num.get(cid)
                    && let Some(c) = ctrl_map.get_mut(&num)
                {
                    c.state = ControlState::Runnable;
                    c.due = None;
                    c.last_seen = Some(LastSeen {
                        caught: true,
                        session: REHEARSAL_RECORDER.to_owned(),
                        date: REHEARSAL_DATE.to_owned(),
                    });
                    has_runnable = true;
                }
            }
            if !has_runnable {
                let nc_id = format!("NC-{next_nc_num}");
                let num = next_nc_num;
                next_nc_num += 1;
                g.controls.push(nc_id.clone());
                id_to_num.insert(nc_id.clone(), num);
                ctrl_map.insert(
                    num,
                    Control {
                        id: nc_id,
                        seed: "CX-001".to_owned(),
                        gate: vec![g.id.clone()],
                        kind: ControlKind::PlantedInput,
                        target: format!("frob-conformance::rehearsal::{}", g.id),
                        defect: format!("synthetic rehearsal control for {}", g.id),
                        expect: format!("fails {}", g.id),
                        last_seen: Some(LastSeen {
                            caught: true,
                            session: REHEARSAL_RECORDER.to_owned(),
                            date: REHEARSAL_DATE.to_owned(),
                        }),
                        feature: None,
                        fixture: Some("fixtures/gauntlet/own_gaunt01_noop_control.toml".to_owned()),
                        due: None,
                        permanent: false,
                        state: ControlState::Runnable,
                        removed_check: None,
                        registered: None,
                    },
                );
            }
        }
    }

    // Mark every due kill gate at `milestone` as `NotFired` with resolving ADR and receipt.
    let due_kills = due_kill_gates(&register, milestone, &Default::default());
    let due_kill_ids: Vec<(String, Option<ScopeKind>)> = due_kills
        .into_iter()
        .map(|k| (k.gate_id, k.scope_kind))
        .collect();
    for (kid, sk) in due_kill_ids {
        if let Some(kg) = register.get_mut(&kid) {
            let scope = sk.map(|_| "default".to_owned());
            kg.kill.decisions.push(synthetic_kill_decision(
                KillOutcome::NotFired,
                REHEARSAL_HELD_ADR,
                milestone,
                scope,
                true,
            ));
        }
    }

    // Build synthetic Controls via canonical TOML serializer so append-only order is guaranteed.
    let ordered_ctrls: Vec<Control> = ctrl_map.into_values().collect();
    let ctrl_toml = serialize_controls_file(&ordered_ctrls);
    let controls = Controls::parse_str(&ctrl_toml, "rehearsal-controls.toml")
        .expect("synthetic rehearsal controls must parse cleanly");

    // Build synthetic PilotRegister ensuring every `pilot:` scope at `milestone` resolves.
    let mut pilots = base_pilots.cloned().unwrap_or_default();
    let template_pilot: Option<PilotRecord> = pilots.pilots.first().cloned();
    for pid in needed_pilot_ids {
        if let Some(rec) = pilots.get_mut(&pid) {
            rec.results.push(synthetic_pilot_result());
        } else if let Some(mut tpl) = template_pilot.clone() {
            tpl.id = pid;
            tpl.results = vec![synthetic_pilot_result()];
            pilots.pilots.push(tpl);
        }
    }

    let mut live_evidence = BTreeSet::new();
    live_evidence.insert(REHEARSAL_RECEIPT.to_owned());
    if let Some(hex) = REHEARSAL_RECEIPT.strip_prefix("blake3:") {
        live_evidence.insert(hex.to_owned());
    }

    let mut live_adrs = BTreeSet::new();
    live_adrs.insert(REHEARSAL_HELD_ADR.to_owned());

    let mut ancestor_commits = BTreeSet::new();
    ancestor_commits.insert(REHEARSAL_COMMIT.to_owned());

    SyntheticPassingEnv {
        register,
        controls,
        pilots,
        live_evidence,
        live_adrs,
        ancestor_commits,
    }
}

/// Ensure a kill row exists in `register` for `kill_id`; if absent (pre-M1 state), synthesize one
/// reading the deciding gates of its bet in `bets` (`N40-32` §2) and record its ledger group in
/// `pending_groups`.
fn ensure_kill_row_or_synthesize(
    register: &mut Register,
    kill_id: &str,
    milestone: &str,
    fallback_text: &str,
    bets: &BetRegister,
    pending_groups: &mut Vec<String>,
) -> Vec<String> {
    if let Some(existing) = register.get(kill_id).filter(|g| g.is_kill()) {
        return existing.kill.reads.clone();
    }
    if let Some(group) = ledger_group_for_kill(kill_id)
        && !pending_groups.iter().any(|g| g == group)
    {
        pending_groups.push(group.to_owned());
    }
    // Derive `reads` from every bet row referencing `kill_id` in `bets.toml` (`N00-28`).
    let mut reads: Vec<String> = Vec::new();
    for bet in &bets.bets {
        if bet.kill_gates.iter().any(|k| k == kill_id) {
            for dg in &bet.deciding_gates {
                if !reads.contains(dg) {
                    reads.push(dg.clone());
                }
            }
        }
    }
    // Filter to gates that actually have a part due at `milestone` (or keep all if none match).
    let due_reads: Vec<String> = reads
        .iter()
        .filter(|gid| {
            register
                .get(gid)
                .is_some_and(|g| g.parts.iter().any(|p| p.milestone == milestone))
        })
        .cloned()
        .collect();
    let effective_reads = if due_reads.is_empty() {
        reads
    } else {
        due_reads
    };

    let mut kg = GateRow {
        id: kill_id.to_owned(),
        kind: Some(Kind::Kill),
        section: "40.4".to_owned(),
        consumers: Vec::new(),
        sources: Vec::new(),
        recurring: false,
        needs: Needs::Simulator,
        blocks_exit: true,
        claim: None,
        claim_id: None,
        threshold: None,
        milestone: None,
        tier: Vec::new(),
        controls: Vec::new(),
        parts: Vec::new(),
        admission: AdmissionFields::default(),
        kill: KillFields::default(),
    };
    kg.kill.trigger = Some(format!("synthetic rehearsal trigger for {kill_id}"));
    kg.kill.fallback = Some(fallback_text.to_owned());
    kg.kill.decided = Some(milestone.to_owned());
    kg.kill.mode = KillMode::Exit;
    kg.kill.reads = effective_reads.clone();
    register.gates.push(kg);
    effective_reads
}

fn mark_gate_part_fail(register: &mut Register, gate_id: &str, milestone: &str) -> bool {
    let Some(g) = register.get_mut(gate_id) else {
        return false;
    };
    let mut changed = false;
    for p in &mut g.parts {
        if p.milestone == milestone && p.pilot_scope_id().is_none() {
            *p = synthetic_fail_part(milestone, p.scope.clone());
            changed = true;
        }
    }
    changed
}

fn mark_gate_part_not_run(register: &mut Register, gate_id: &str, milestone: &str) -> bool {
    let Some(g) = register.get_mut(gate_id) else {
        return false;
    };
    let mut changed = false;
    for p in &mut g.parts {
        if p.milestone == milestone && p.pilot_scope_id().is_none() {
            *p = synthetic_not_run_part(milestone, p.scope.clone());
            changed = true;
        }
    }
    changed
}

fn record_kill_fired(
    register: &mut Register,
    kill_id: &str,
    milestone: &str,
    adr: &str,
    include_receipt: bool,
    live_adrs: &mut BTreeSet<String>,
) {
    live_adrs.insert(adr.to_owned());
    if let Some(kg) = register.get_mut(kill_id) {
        let scope = kg.kill.scope_kind.map(|_| "rehearsal-scope".to_owned());
        // Replace any baseline `not-fired` entry at `milestone` with `fired`.
        kg.kill
            .decisions
            .retain(|d| d.exit.as_deref() != Some(milestone));
        kg.kill.decisions.push(synthetic_kill_decision(
            KillOutcome::Fired,
            adr,
            milestone,
            scope,
            include_receipt,
        ));
    }
}

fn remove_kill_decision_at(register: &mut Register, kill_id: &str, milestone: &str) {
    if let Some(kg) = register.get_mut(kill_id) {
        kg.kill
            .decisions
            .retain(|d| d.exit.as_deref() != Some(milestone));
    }
}

/// Rehearse one of the twenty `[[fallback_exit]]` rows (`N40-32` §2, steps 1..5).
#[allow(clippy::too_many_arguments)]
pub fn rehearse_row(
    row_id: FallbackRowId,
    live_register: &Register,
    bets: &BetRegister,
    milestones: Option<&MilestoneRegistry>,
    controls: &Controls,
    pilots: Option<&PilotRegister>,
    root: Option<&Path>,
) -> Result<RehearsalOutcome, ExitQueryError> {
    rehearse_row_inner(
        row_id,
        live_register,
        bets,
        milestones,
        controls,
        pilots,
        root,
        true,
    )
}

/// Rehearse one kill-backed `[[fallback_exit]]` row with the cited receipt stripped from its kill
/// decision (`RC-13` / `kill-decision-without-receipt`, `N40-32` E2E & negative controls).
#[allow(clippy::too_many_arguments)]
pub fn rehearse_row_without_receipt(
    row_id: FallbackRowId,
    live_register: &Register,
    bets: &BetRegister,
    milestones: Option<&MilestoneRegistry>,
    controls: &Controls,
    pilots: Option<&PilotRegister>,
    root: Option<&Path>,
) -> Result<RehearsalOutcome, ExitQueryError> {
    rehearse_row_inner(
        row_id,
        live_register,
        bets,
        milestones,
        controls,
        pilots,
        root,
        false,
    )
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn rehearse_row_inner(
    row_id: FallbackRowId,
    live_register: &Register,
    bets: &BetRegister,
    milestones: Option<&MilestoneRegistry>,
    controls: &Controls,
    pilots: Option<&PilotRegister>,
    root: Option<&Path>,
    include_kill_receipt: bool,
) -> Result<RehearsalOutcome, ExitQueryError> {
    let row = live_register
        .fallback_exits
        .get(row_id.table_index())
        .cloned()
        .unwrap_or_else(|| row_id.canonical_row());
    let ms = row.milestone.clone();

    let mut env = build_synthetic_passing_env(live_register, &ms, controls, pilots);
    let mut pending_groups = Vec::new();
    let mut gates_failed = Vec::new();
    let mut decisions_recorded = Vec::new();
    let mut extra_caps: Vec<CapabilityRemovedEntry> = Vec::new();

    // Clone base register for Step 5 (control without decision/variant).
    let mut reg_with = env.register.clone();
    let mut reg_without = env.register.clone();
    let mut variant_with: Option<VariantRecord> = None;

    match row_id {
        // Pure kill-gate-driven rows (13 rows).
        FallbackRowId::M0Bet04Worker
        | FallbackRowId::M0McpSocketThenCli
        | FallbackRowId::M1Bet19ConventionalProgram
        | FallbackRowId::M2Bet18Templates
        | FallbackRowId::M2Bet09Metal
        | FallbackRowId::M3Bet06Baselines
        | FallbackRowId::M3Bet2223SearchAttribution
        | FallbackRowId::M4Bet17LowRank
        | FallbackRowId::M4Bet20Regions
        | FallbackRowId::M5Bet11Certificates
        | FallbackRowId::M5Bet28NoData
        | FallbackRowId::M5Bet29Structure
        | FallbackRowId::M7Bet13UnderTen
        | FallbackRowId::M7Bet14Tie => {
            let kill_ids: Vec<String> = row
                .kill_gates
                .iter()
                .filter(|k| k.starts_with("KILL-"))
                .cloned()
                .collect();
            for kid in &kill_ids {
                let reads = ensure_kill_row_or_synthesize(
                    &mut reg_with,
                    kid,
                    &ms,
                    &row.exit_with,
                    bets,
                    &mut pending_groups,
                );
                let _ = ensure_kill_row_or_synthesize(
                    &mut reg_without,
                    kid,
                    &ms,
                    &row.exit_with,
                    bets,
                    &mut Vec::new(),
                );
                for gid in &reads {
                    let changed_w = mark_gate_part_fail(&mut reg_with, gid, &ms);
                    let _ = mark_gate_part_fail(&mut reg_without, gid, &ms);
                    if changed_w && !gates_failed.contains(gid) {
                        gates_failed.push(gid.clone());
                    }
                }
                let adr = format!("docs/adr/ADR-REHEARSAL-{kid}-{ms}.md");
                record_kill_fired(
                    &mut reg_with,
                    kid,
                    &ms,
                    &adr,
                    include_kill_receipt,
                    &mut env.live_adrs,
                );
                remove_kill_decision_at(&mut reg_without, kid, &ms);
                decisions_recorded.push(format!("{kid}=fired ({adr})"));
            }
            // For M5 BET-28 / no data arrives, also set `GATE-GROUND-10` (Reality import lane) to `no-claim`.
            if row_id == FallbackRowId::M5Bet28NoData
                && let Some(g10) = reg_with.get_mut("GATE-GROUND-10")
            {
                if g10.parts.is_empty() {
                    let mut p = synthetic_not_run_part(&ms, None);
                    p.status = Status::NoClaim;
                    g10.parts.push(p);
                } else {
                    for p in &mut g10.parts {
                        p.status = Status::NoClaim;
                    }
                }
            }
        }
        FallbackRowId::M1FoundationFails => {
            // Symbolic/proof/GPU foundation fails admission; M1 keeps FrankenSim, asupersync, FrankenSQLite.
            let v = m1_failed_admission_variant();
            env.live_adrs.insert(v.adr.clone());
            for vg in &v.gates {
                if mark_gate_part_not_run(&mut reg_with, &vg.gate_id, &ms) {
                    gates_failed.push(vg.gate_id.clone());
                }
                let _ = mark_gate_part_not_run(&mut reg_without, &vg.gate_id, &ms);
            }
            decisions_recorded.push(format!("failed-admission-record ({})", v.adr));
            extra_caps.push(CapabilityRemovedEntry {
                source: "record:failed-admission".to_owned(),
                fallback: row.exit_with.clone(),
                lost: row.lost.clone(),
            });
            variant_with = Some(v);
        }
        FallbackRowId::M2NoGpu => {
            // OPEN-SPARK-1 unratified or both device families fail -> no-GPU variant (N40-33).
            let v = load_or_fixture_m2_no_gpu_variant(root);
            env.live_adrs.insert(v.adr.clone());
            let mut m2_device_gates: BTreeSet<String> =
                v.gates.iter().map(|vg| vg.gate_id.clone()).collect();
            // Also include EVERY gate due at M2 in `reg_with` whose declared tiers are device-only!
            // If a new device-only gate was added to M2 without being listed in `v`, leaving it
            // `not-run` causes `query_exit_in_memory` to fail and name it (`RC-49`)!
            for g in &reg_with.gates {
                if !g.is_kill()
                    && g.blocks_exit
                    && g.parts.iter().any(|p| p.milestone == ms)
                    && is_device_only_gate(g)
                {
                    m2_device_gates.insert(g.id.clone());
                }
            }
            for gid in m2_device_gates {
                if mark_gate_part_not_run(&mut reg_with, &gid, &ms) {
                    gates_failed.push(gid.clone());
                }
                let _ = mark_gate_part_not_run(&mut reg_without, &gid, &ms);
            }
            decisions_recorded.push(format!("variant:{} ({})", v.id, v.adr));
            variant_with = Some(v);
        }
        FallbackRowId::M2Bet34StrictAdjudicator => {
            // BET-34: referee covers too little at M2 (`GATE-FID-03` record + `KILL-SHADOW`).
            let _ = ensure_kill_row_or_synthesize(
                &mut reg_with,
                "KILL-SHADOW",
                &ms,
                &row.exit_with,
                bets,
                &mut pending_groups,
            );
            let _ = ensure_kill_row_or_synthesize(
                &mut reg_without,
                "KILL-SHADOW",
                &ms,
                &row.exit_with,
                bets,
                &mut Vec::new(),
            );
            // Both `GATE-FID-03` and `GATE-FID-07` reflect insufficient referee coverage.
            if mark_gate_part_fail(&mut reg_with, "GATE-FID-07", &ms) {
                gates_failed.push("GATE-FID-07".to_owned());
            }
            let _ = mark_gate_part_fail(&mut reg_without, "GATE-FID-07", &ms);
            if mark_gate_part_fail(&mut reg_without, "GATE-FID-03", &ms) {
                gates_failed.push("GATE-FID-03".to_owned());
            }
            // With decision recorded: `GATE-FID-03` names `strict` as adjudicator per its threshold,
            // and `KILL-SHADOW` fires with ADR + receipt.
            if let Some(g) = reg_with.get_mut("GATE-FID-03") {
                for p in &mut g.parts {
                    if p.milestone == ms {
                        *p = synthetic_pass_part(&ms, p.scope.clone());
                        p.measured =
                            "referee coverage 72% (<90%); `strict` profile named adjudicator for uncovered classes"
                                .to_owned();
                    }
                }
            }
            let adr = "docs/adr/ADR-REHEARSAL-KILL-SHADOW-M2.md";
            record_kill_fired(
                &mut reg_with,
                "KILL-SHADOW",
                &ms,
                adr,
                include_kill_receipt,
                &mut env.live_adrs,
            );
            remove_kill_decision_at(&mut reg_without, "KILL-SHADOW", &ms);
            decisions_recorded.push(format!(
                "GATE-FID-03 strict-adjudicator record; KILL-SHADOW=fired ({adr})"
            ));
        }
        FallbackRowId::M3Bet21FixedN => {
            // BET-21 has no kill gate; its written consequence authorizes fixed-n confirmation.
            let v = m3_bet21_fixed_n_variant();
            env.live_adrs.insert(v.adr.clone());
            for vg in &v.gates {
                if mark_gate_part_not_run(&mut reg_with, &vg.gate_id, &ms) {
                    gates_failed.push(vg.gate_id.clone());
                }
                let _ = mark_gate_part_not_run(&mut reg_without, &vg.gate_id, &ms);
            }
            decisions_recorded.push(format!("consequence:BET-21 ({})", v.adr));
            extra_caps.push(CapabilityRemovedEntry {
                source: "consequence:BET-21".to_owned(),
                fallback: row.exit_with.clone(),
                lost: row.lost.clone(),
            });
            variant_with = Some(v);
        }
        FallbackRowId::M3NoNeutralParty => {
            // OPEN-PROG-2 default ADR: partial gate labelled `self-adjudicated`.
            let v = m3_open_prog2_self_adjudicated_variant();
            env.live_adrs.insert(v.adr.clone());
            if let Some(g) = reg_without.get_mut("GATE-TENFOLD-11") {
                for p in &mut g.parts {
                    if p.milestone == ms {
                        p.status = Status::Blocked;
                        p.open_question = Some("OPEN-PROG-2".to_owned());
                        p.detail = Some("OPEN-PROG-2: no neutral party named".to_owned());
                    }
                }
            }
            for vg in &v.gates {
                if mark_gate_part_not_run(&mut reg_with, &vg.gate_id, &ms) {
                    gates_failed.push(vg.gate_id.clone());
                }
            }
            decisions_recorded.push(format!("OPEN-PROG-2=default ({})", v.adr));
            extra_caps.push(CapabilityRemovedEntry {
                source: "OPEN-PROG-2".to_owned(),
                fallback: row.exit_with.clone(),
                lost: row.lost.clone(),
            });
            variant_with = Some(v);
        }
        FallbackRowId::M4NoFamilyPolicy => {
            // BET-15 / OPEN-CORTEX-1: KILL-FAMILY fired + m4-no-family-policy variant (N40-34).
            let v = load_or_fixture_m4_no_family_variant(root);
            env.live_adrs.insert(v.adr.clone());
            let reads = ensure_kill_row_or_synthesize(
                &mut reg_with,
                "KILL-FAMILY",
                &ms,
                &row.exit_with,
                bets,
                &mut pending_groups,
            );
            let _ = ensure_kill_row_or_synthesize(
                &mut reg_without,
                "KILL-FAMILY",
                &ms,
                &row.exit_with,
                bets,
                &mut Vec::new(),
            );
            for gid in &reads {
                let changed_w = mark_gate_part_fail(&mut reg_with, gid, &ms);
                let _ = mark_gate_part_fail(&mut reg_without, gid, &ms);
                if changed_w && !gates_failed.contains(gid) {
                    gates_failed.push(gid.clone());
                }
            }
            let adr = "docs/adr/ADR-REHEARSAL-KILL-FAMILY-M4.md";
            record_kill_fired(
                &mut reg_with,
                "KILL-FAMILY",
                &ms,
                adr,
                include_kill_receipt,
                &mut env.live_adrs,
            );
            remove_kill_decision_at(&mut reg_without, "KILL-FAMILY", &ms);
            decisions_recorded.push(format!(
                "KILL-FAMILY=fired ({adr}); variant:{} ({})",
                v.id, v.adr
            ));
            variant_with = Some(v);
        }
    }

    // Step 3: Propagate kill decisions (`N40-03`).
    let propagated_with = apply_decisions(&reg_with);
    let propagated_without = apply_decisions(&reg_without);

    // Step 4: Exit query WITH decision / variant recorded.
    let opts_with = ExitQueryOptions {
        root: None,
        exit_commit: Some(REHEARSAL_COMMIT.to_owned()),
        variant: variant_with.as_ref(),
        live_evidence: Some(env.live_evidence.clone()),
        live_adrs: Some(env.live_adrs.clone()),
        ancestor_commits: Some(env.ancestor_commits.clone()),
        demonstration_receipts_present: Some(true),
        capabilities_removed: extra_caps,
        ..ExitQueryOptions::default()
    };
    let with_decision = query_exit_in_memory(
        &ms,
        &propagated_with,
        milestones,
        &env.controls,
        &[],
        Some(&env.pilots),
        &opts_with,
    )?;

    // Step 5: Control exit query WITHOUT decision / variant recorded.
    let opts_without = ExitQueryOptions {
        root: None,
        exit_commit: Some(REHEARSAL_COMMIT.to_owned()),
        variant: None,
        live_evidence: Some(env.live_evidence),
        live_adrs: Some(env.live_adrs),
        ancestor_commits: Some(env.ancestor_commits),
        demonstration_receipts_present: Some(true),
        ..ExitQueryOptions::default()
    };
    let without_decision = query_exit_in_memory(
        &ms,
        &propagated_without,
        milestones,
        &env.controls,
        &[],
        Some(&env.pilots),
        &opts_without,
    )?;

    // Detect RC-49 (`device-only-gate-in-m2`) or RC-13 (`kill-decision-without-receipt`).
    let mut device_only_m2_blockers = Vec::new();
    if row_id == FallbackRowId::M2NoGpu && !with_decision.is_exit_ready() {
        for blk in &with_decision.blocking {
            if reg_with.get(&blk.gate_id).is_some_and(is_device_only_gate) {
                device_only_m2_blockers.push(blk.gate_id.clone());
            }
        }
        device_only_m2_blockers.sort();
        device_only_m2_blockers.dedup();
    }

    let diagnostic_reason = if !device_only_m2_blockers.is_empty() {
        Some(REASON_DEVICE_ONLY_GATE_IN_M2.to_owned())
    } else if !with_decision.is_exit_ready()
        && with_decision
            .blocking
            .iter()
            .any(|b| b.reason == "evidence-unresolved" && b.detail.contains("RC-13"))
    {
        Some(REASON_KILL_DECISION_WITHOUT_RECEIPT.to_owned())
    } else if !with_decision.is_exit_ready() {
        Some(REASON_FALLBACK_EXIT_WITHOUT_DECISION.to_owned())
    } else {
        None
    };

    Ok(RehearsalOutcome {
        row_id: row_id.slug().to_owned(),
        milestone: ms,
        row,
        gates_failed,
        decisions_recorded,
        pending_groups,
        with_decision,
        without_decision,
        device_only_m2_blockers,
        diagnostic_reason,
    })
}

/// Result of a two-milestone fallback chain rehearsal (`N40-32` Considerations).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainRehearsalOutcome {
    pub name: String,
    pub first_report: ExitReport,
    pub second_report: ExitReport,
}

impl ChainRehearsalOutcome {
    #[must_use]
    pub fn passed(&self) -> bool {
        self.first_report.is_exit_ready() && self.second_report.is_exit_ready()
    }
}

/// Rehearse Chain 1 (`N40-32` Considerations): ALL M2 fallbacks fire together (no-GPU variant +
/// `KILL-PHYLUM` + `KILL-BUCKET` + `KILL-METAL` + `BET-34` strict adjudicator), M2 exits
/// `exit-ready`, and then M3 exits `exit-ready` inheriting the M2 fallback state.
pub fn rehearse_chain_m2_then_m3(
    live_register: &Register,
    bets: &BetRegister,
    milestones: Option<&MilestoneRegistry>,
    controls: &Controls,
    pilots: Option<&PilotRegister>,
    root: Option<&Path>,
) -> Result<ChainRehearsalOutcome, ExitQueryError> {
    // Stage 1: M2 with all four M2 fallbacks active simultaneously.
    let mut env_m2 = build_synthetic_passing_env(live_register, "M2", controls, pilots);
    let v_m2 = load_or_fixture_m2_no_gpu_variant(root);
    env_m2.live_adrs.insert(v_m2.adr.clone());
    for vg in &v_m2.gates {
        let _ = mark_gate_part_not_run(&mut env_m2.register, &vg.gate_id, "M2");
    }
    let mut pending = Vec::new();
    for (kid, fb) in [
        (
            "KILL-PHYLUM",
            "Per-family templates with per-world parameter variants",
        ),
        (
            "KILL-BUCKET",
            "Per-family templates with per-world parameter variants",
        ),
        (
            "KILL-METAL",
            "CUDA trains; the Mac keeps the world bank, proof, replay and `batch-cpu`",
        ),
        (
            "KILL-SHADOW",
            "The `strict` profile as named adjudicator, with results that say so",
        ),
    ] {
        let reads =
            ensure_kill_row_or_synthesize(&mut env_m2.register, kid, "M2", fb, bets, &mut pending);
        for gid in &reads {
            let _ = mark_gate_part_fail(&mut env_m2.register, gid, "M2");
        }
        let adr = format!("docs/adr/ADR-CHAIN-{kid}-M2.md");
        record_kill_fired(
            &mut env_m2.register,
            kid,
            "M2",
            &adr,
            true,
            &mut env_m2.live_adrs,
        );
    }
    if let Some(g) = env_m2.register.get_mut("GATE-FID-03") {
        for p in &mut g.parts {
            if p.milestone == "M2" {
                *p = synthetic_pass_part("M2", p.scope.clone());
                p.measured =
                    "referee coverage 72% (<90%); `strict` profile named adjudicator".to_owned();
            }
        }
    }
    let prop_m2 = apply_decisions(&env_m2.register);
    let opts_m2 = ExitQueryOptions {
        exit_commit: Some(REHEARSAL_COMMIT.to_owned()),
        variant: Some(&v_m2),
        live_evidence: Some(env_m2.live_evidence),
        live_adrs: Some(env_m2.live_adrs),
        ancestor_commits: Some(env_m2.ancestor_commits),
        demonstration_receipts_present: Some(true),
        ..ExitQueryOptions::default()
    };
    let first_report = query_exit_in_memory(
        "M2",
        &prop_m2,
        milestones,
        &env_m2.controls,
        &[],
        Some(&env_m2.pilots),
        &opts_m2,
    )?;

    // Stage 2: M3 inherits M2's fired decisions, synthesized controls/pilots, and CPU-only posture.
    let mut env_m3 =
        build_synthetic_passing_env(&prop_m2, "M3", &env_m2.controls, Some(&env_m2.pilots));
    let v_m3 = m3_inherited_no_gpu_variant();
    env_m3.live_adrs.insert(v_m3.adr.clone());
    for vg in &v_m3.gates {
        let _ = mark_gate_part_not_run(&mut env_m3.register, &vg.gate_id, "M3");
    }
    // Carry fired M2 kill decisions forward into M3's live ADR set.
    for kid in ["KILL-PHYLUM", "KILL-BUCKET", "KILL-METAL", "KILL-SHADOW"] {
        env_m3
            .live_adrs
            .insert(format!("docs/adr/ADR-CHAIN-{kid}-M2.md"));
    }
    let carried_caps = first_report.capabilities_removed.clone();
    let prop_m3 = apply_decisions(&env_m3.register);
    let opts_m3 = ExitQueryOptions {
        exit_commit: Some(REHEARSAL_COMMIT.to_owned()),
        variant: Some(&v_m3),
        live_evidence: Some(env_m3.live_evidence),
        live_adrs: Some(env_m3.live_adrs),
        ancestor_commits: Some(env_m3.ancestor_commits),
        demonstration_receipts_present: Some(true),
        capabilities_removed: carried_caps,
        ..ExitQueryOptions::default()
    };
    let second_report = query_exit_in_memory(
        "M3",
        &prop_m3,
        milestones,
        &env_m3.controls,
        &[],
        Some(&env_m3.pilots),
        &opts_m3,
    )?;

    Ok(ChainRehearsalOutcome {
        name: "chain_m2_fallbacks_then_m3".to_owned(),
        first_report,
        second_report,
    })
}

/// Rehearse Chain 2 (`N40-32` Considerations): ALL M4 fallbacks fire together (no family policy +
/// `KILL-RANK` + `KILL-LADDER` + `KILL-AUGUR-REGION`), M4 exits `exit-ready`, and then M7 exits
/// `exit-ready` inheriting the M4 fallback state.
pub fn rehearse_chain_m4_then_m7(
    live_register: &Register,
    bets: &BetRegister,
    milestones: Option<&MilestoneRegistry>,
    controls: &Controls,
    pilots: Option<&PilotRegister>,
    root: Option<&Path>,
) -> Result<ChainRehearsalOutcome, ExitQueryError> {
    let mut env_m4 = build_synthetic_passing_env(live_register, "M4", controls, pilots);
    let v_m4 = load_or_fixture_m4_no_family_variant(root);
    env_m4.live_adrs.insert(v_m4.adr.clone());
    let mut pending = Vec::new();
    for (kid, fb) in [
        ("KILL-FAMILY", "The variant with no family policy"),
        (
            "KILL-RANK",
            "Cheap rungs that discard only; the fixed halving table",
        ),
        (
            "KILL-LADDER",
            "Cheap rungs that discard only; the fixed halving table",
        ),
        (
            "KILL-AUGUR-REGION",
            "Dual witnesses, monotone bounds and sampled coverage labelled `Estimated`",
        ),
    ] {
        let reads =
            ensure_kill_row_or_synthesize(&mut env_m4.register, kid, "M4", fb, bets, &mut pending);
        for gid in &reads {
            let _ = mark_gate_part_fail(&mut env_m4.register, gid, "M4");
        }
        let adr = format!("docs/adr/ADR-CHAIN-{kid}-M4.md");
        record_kill_fired(
            &mut env_m4.register,
            kid,
            "M4",
            &adr,
            true,
            &mut env_m4.live_adrs,
        );
    }
    let prop_m4 = apply_decisions(&env_m4.register);
    let opts_m4 = ExitQueryOptions {
        exit_commit: Some(REHEARSAL_COMMIT.to_owned()),
        variant: Some(&v_m4),
        live_evidence: Some(env_m4.live_evidence),
        live_adrs: Some(env_m4.live_adrs),
        ancestor_commits: Some(env_m4.ancestor_commits),
        demonstration_receipts_present: Some(true),
        ..ExitQueryOptions::default()
    };
    let first_report = query_exit_in_memory(
        "M4",
        &prop_m4,
        milestones,
        &env_m4.controls,
        &[],
        Some(&env_m4.pilots),
        &opts_m4,
    )?;

    // Stage 2: M7 inherits M4's fired decisions, synthesized controls/pilots, and capability limits.
    let mut env_m7 =
        build_synthetic_passing_env(&prop_m4, "M7", &env_m4.controls, Some(&env_m4.pilots));
    for kid in [
        "KILL-FAMILY",
        "KILL-RANK",
        "KILL-LADDER",
        "KILL-AUGUR-REGION",
    ] {
        env_m7
            .live_adrs
            .insert(format!("docs/adr/ADR-CHAIN-{kid}-M4.md"));
    }
    let carried_caps = first_report.capabilities_removed.clone();
    let prop_m7 = apply_decisions(&env_m7.register);
    let opts_m7 = ExitQueryOptions {
        exit_commit: Some(REHEARSAL_COMMIT.to_owned()),
        variant: None,
        live_evidence: Some(env_m7.live_evidence),
        live_adrs: Some(env_m7.live_adrs),
        ancestor_commits: Some(env_m7.ancestor_commits),
        demonstration_receipts_present: Some(true),
        capabilities_removed: carried_caps,
        ..ExitQueryOptions::default()
    };
    let second_report = query_exit_in_memory(
        "M7",
        &prop_m7,
        milestones,
        &env_m7.controls,
        &[],
        Some(&env_m7.pilots),
        &opts_m7,
    )?;

    Ok(ChainRehearsalOutcome {
        name: "chain_m4_fallbacks_then_m7".to_owned(),
        first_report,
        second_report,
    })
}

/// Result of the all-defaults rehearsal across M0..=M5 and M7 (`N40-32` §3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllDefaultsReport {
    pub reports: BTreeMap<String, ExitReport>,
}

impl AllDefaultsReport {
    /// True if all seven milestones (`M0..=M5`, `M7`) return `exit-ready` and list their printed limits.
    #[must_use]
    pub fn all_exit_ready(&self) -> bool {
        ALL_DEFAULTS_MILESTONES.iter().all(|ms| {
            self.reports
                .get(*ms)
                .is_some_and(|r| r.is_exit_ready() && !r.capabilities_removed.is_empty())
        })
    }
}

/// Rehearse the all-defaults posture across `M0, M1, M2, M3, M4, M5, M7` (`N40-32` §3).
///
/// Every owner question remains at its fail-closed default: GPU results exploratory (`m2-no-gpu`),
/// default compute envelope, no rank-agreement experiment above it (`KILL-RANK` discard-only),
/// no pretraining (`m4-no-family-policy`), pinned incumbent CPU engine as adjudicator, adapter for
/// the test only, comparator-only SMT, `reality: no-claim`, generic cards and assumed norms,
/// `self-adjudicated` ten-fold ratio, and private repository.
pub fn rehearse_all_defaults(
    live_register: &Register,
    bets: &BetRegister,
    milestones: Option<&MilestoneRegistry>,
    controls: &Controls,
    pilots: Option<&PilotRegister>,
    root: Option<&Path>,
) -> Result<AllDefaultsReport, ExitQueryError> {
    let default_limits: Vec<CapabilityRemovedEntry> = ALL_DEFAULTS_LIMITS
        .iter()
        .map(|(src, fb, lost)| CapabilityRemovedEntry {
            source: (*src).to_owned(),
            fallback: (*fb).to_owned(),
            lost: (*lost).to_owned(),
        })
        .collect();

    let mut reports = BTreeMap::new();
    for &ms in ALL_DEFAULTS_MILESTONES {
        let mut env = build_synthetic_passing_env(live_register, ms, controls, pilots);
        let mut active_variant: Option<VariantRecord> = None;

        match ms {
            "M2" => {
                let v = load_or_fixture_m2_no_gpu_variant(root);
                env.live_adrs.insert(v.adr.clone());
                for vg in &v.gates {
                    let _ = mark_gate_part_not_run(&mut env.register, &vg.gate_id, "M2");
                }
                active_variant = Some(v);
            }
            "M3" => {
                // Combine inherited M2 no-GPU exclusion + OPEN-PROG-2 self-adjudicated default.
                let mut combined = m3_open_prog2_self_adjudicated_variant();
                for (gid, reason) in M3_NO_GPU_INHERITED_GATES {
                    combined.gates.push(VariantGateEntry {
                        gate_id: (*gid).to_owned(),
                        reason: (*reason).to_owned(),
                    });
                }
                combined.gates.sort();
                env.live_adrs.insert(combined.adr.clone());
                for vg in &combined.gates {
                    let _ = mark_gate_part_not_run(&mut env.register, &vg.gate_id, "M3");
                }
                active_variant = Some(combined);
            }
            "M4" => {
                let mut v = load_or_fixture_m4_no_family_variant(root);
                // Under OPEN-SPARK-1 default, M4 device-only gates (GATE-SPARK-13, -14) also stay
                // `not run (variant)` rather than pretending to run on a GPU.
                for (gid, reason) in [
                    (
                        "GATE-SPARK-13",
                        "Device fleet scaling: inherited m2-no-gpu variant (OPEN-SPARK-1 default)",
                    ),
                    (
                        "GATE-SPARK-14",
                        "Device replay determinism: inherited m2-no-gpu variant (OPEN-SPARK-1 default)",
                    ),
                ] {
                    if v.reason_for(gid).is_none() {
                        v.gates.push(VariantGateEntry {
                            gate_id: gid.to_owned(),
                            reason: reason.to_owned(),
                        });
                    }
                }
                v.gates.sort();
                env.live_adrs.insert(v.adr.clone());
                for vg in &v.gates {
                    let _ = mark_gate_part_not_run(&mut env.register, &vg.gate_id, "M4");
                }
                // Under default compute envelope, no rank-agreement experiment above E0:
                // cheap rungs discard only (`KILL-RANK` fired).
                let reads = ensure_kill_row_or_synthesize(
                    &mut env.register,
                    "KILL-RANK",
                    "M4",
                    "Cheap rungs that discard only",
                    bets,
                    &mut Vec::new(),
                );
                for gid in &reads {
                    let _ = mark_gate_part_fail(&mut env.register, gid, "M4");
                }
                record_kill_fired(
                    &mut env.register,
                    "KILL-RANK",
                    "M4",
                    "docs/adr/ADR-ALL-DEFAULTS-KILL-RANK-M4.md",
                    true,
                    &mut env.live_adrs,
                );
                active_variant = Some(v);
            }
            "M5" => {
                // Under OPEN-GAUNT-1 / OPEN-GROUND-2 defaults: `reality: no-claim` everywhere.
                if let Some(g10) = env.register.get_mut("GATE-GROUND-10") {
                    if g10.parts.is_empty() {
                        let mut p = synthetic_not_run_part("M5", None);
                        p.status = Status::NoClaim;
                        g10.parts.push(p);
                    } else {
                        for p in &mut g10.parts {
                            p.status = Status::NoClaim;
                        }
                    }
                }
            }
            _ => {}
        }

        let prop = apply_decisions(&env.register);
        let opts = ExitQueryOptions {
            exit_commit: Some(REHEARSAL_COMMIT.to_owned()),
            variant: active_variant.as_ref(),
            live_evidence: Some(env.live_evidence),
            live_adrs: Some(env.live_adrs),
            ancestor_commits: Some(env.ancestor_commits),
            demonstration_receipts_present: Some(true),
            capabilities_removed: default_limits.clone(),
            ..ExitQueryOptions::default()
        };
        let rep = query_exit_in_memory(
            ms,
            &prop,
            milestones,
            &env.controls,
            &[],
            Some(&env.pilots),
            &opts,
        )?;
        reports.insert(ms.to_owned(), rep);
    }

    Ok(AllDefaultsReport { reports })
}

/// Status of one bet in the 37-bet route coverage check (`N40-32` §4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BetCoverageStatus {
    /// Covered by a `[[fallback_exit]]` row, a ledger-generated passing rehearsal, or a
    /// non-empty written consequence (`BET-08`, `BET-10`, `BET-21`).
    Covered { route: String },
    /// Explicitly excluded because `BET-12`'s schedule-gate re-plan pause stops M1 by design.
    ScheduleException { reason: String },
    /// Missing M1 ledger group before the M1 exit (`pending: <bead>`, not a failure before M1).
    Pending { ledger_bead: String },
    /// Failure: missing ledger group at/after M1 exit (or missing M0 group), or synthetic rehearsal failed.
    Failed { detail: String },
}

impl BetCoverageStatus {
    #[must_use]
    pub const fn is_failure(&self) -> bool {
        matches!(self, Self::Failed { .. })
    }

    #[must_use]
    pub const fn is_covered_or_exception(&self) -> bool {
        matches!(self, Self::Covered { .. } | Self::ScheduleException { .. })
    }

    #[must_use]
    pub fn pending_bead(&self) -> Option<&str> {
        match self {
            Self::Pending { ledger_bead } => Some(ledger_bead.as_str()),
            _ => None,
        }
    }
}

/// Complete coverage report across all 37 base program bets (`BET-01`..`BET-37`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BetCoverageReport {
    pub reference_milestone: String,
    pub total_bets_checked: usize,
    pub entries: BTreeMap<String, BetCoverageStatus>,
}

impl BetCoverageReport {
    #[must_use]
    pub fn failures(&self) -> Vec<(&str, &str)> {
        self.entries
            .iter()
            .filter_map(|(id, st)| match st {
                BetCoverageStatus::Failed { detail } => Some((id.as_str(), detail.as_str())),
                _ => None,
            })
            .collect()
    }

    #[must_use]
    pub fn pending(&self) -> Vec<(&str, &str)> {
        self.entries
            .iter()
            .filter_map(|(id, st)| match st {
                BetCoverageStatus::Pending { ledger_bead } => {
                    Some((id.as_str(), ledger_bead.as_str()))
                }
                _ => None,
            })
            .collect()
    }

    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.total_bets_checked == BASE_BET_COUNT && self.failures().is_empty()
    }

    #[must_use]
    pub fn all_covered(&self) -> bool {
        self.total_bets_checked == BASE_BET_COUNT
            && self
                .entries
                .values()
                .all(BetCoverageStatus::is_covered_or_exception)
    }
}

fn is_base_bet(bet: &BetRow) -> bool {
    bet.id
        .strip_prefix("BET-")
        .and_then(|s| s.parse::<u32>().ok())
        .is_some_and(|n| (1..=37).contains(&n))
}

fn fallback_row_covers_bet(register: &Register, bet: &BetRow) -> Option<String> {
    let rows = if register.fallback_exits.is_empty() {
        canonical_fallback_exit_rows()
    } else {
        register.fallback_exits.clone()
    };
    for r in &rows {
        if r.failure.contains(&bet.id)
            || r.kill_gates
                .iter()
                .any(|k| k == &format!("consequence:{}", bet.id))
            || (!bet.kill_gates.is_empty()
                && bet
                    .kill_gates
                    .iter()
                    .all(|kg| r.kill_gates.iter().any(|rk| rk == kg)))
        {
            return Some(format!("fallback_exit({}, {})", r.milestone, r.exit_with));
        }
    }
    None
}

/// Run a ledger-generated synthetic rehearsal for `bet` at its first kill-decided milestone
/// (using the kill row(s) already committed in `register`).
fn rehearse_bet_from_ledger(
    register: &Register,
    bet: &BetRow,
    milestones: Option<&MilestoneRegistry>,
    controls: &Controls,
    pilots: Option<&PilotRegister>,
) -> Result<(), String> {
    // Pick the milestone where the bet's kill gate(s) are decided (or the bet's last milestone).
    let target_ms = bet
        .kill_gates
        .iter()
        .filter_map(|kid| register.get(kid).and_then(|g| g.kill.decided.as_deref()))
        .find(|m| bet.milestones.iter().any(|bm| bm == m))
        .or_else(|| {
            bet.kill_gates
                .iter()
                .filter_map(|kid| register.get(kid).and_then(|g| g.kill.decided.as_deref()))
                .next()
        })
        .or_else(|| bet.milestones.last().map(String::as_str))
        .unwrap_or("M0")
        .to_owned();

    let mut env = build_synthetic_passing_env(register, &target_ms, controls, pilots);
    for kid in &bet.kill_gates {
        let reads: Vec<String> = env
            .register
            .get(kid)
            .map(|g| g.kill.reads.clone())
            .unwrap_or_default();
        for gid in &reads {
            let _ = mark_gate_part_fail(&mut env.register, gid, &target_ms);
        }
        let adr = format!("docs/adr/ADR-COV-{}-{kid}-{target_ms}.md", bet.id);
        record_kill_fired(
            &mut env.register,
            kid,
            &target_ms,
            &adr,
            true,
            &mut env.live_adrs,
        );
    }

    // If firing `bet.kill_gates` caused any dependent `follows` kill gate to become due at
    // `target_ms`, record its decision as `NotFired` with resolving ADR and receipt.
    let follow_missing: Vec<(String, Option<ScopeKind>)> =
        due_kill_gates(&env.register, &target_ms, &Default::default())
            .into_iter()
            .filter(|k| matches!(k.status, crate::register::kill::KillDueStatus::Missing))
            .map(|k| (k.gate_id, k.scope_kind))
            .collect();
    for (fkid, sk) in follow_missing {
        if let Some(kg) = env.register.get_mut(&fkid) {
            let scope = sk.map(|_| "default".to_owned());
            kg.kill.decisions.push(synthetic_kill_decision(
                KillOutcome::NotFired,
                REHEARSAL_HELD_ADR,
                &target_ms,
                scope,
                true,
            ));
        }
    }

    let prop = apply_decisions(&env.register);
    let opts = ExitQueryOptions {
        exit_commit: Some(REHEARSAL_COMMIT.to_owned()),
        live_evidence: Some(env.live_evidence),
        live_adrs: Some(env.live_adrs),
        ancestor_commits: Some(env.ancestor_commits),
        demonstration_receipts_present: Some(true),
        ..ExitQueryOptions::default()
    };
    let rep = query_exit_in_memory(
        &target_ms,
        &prop,
        milestones,
        &env.controls,
        &[],
        Some(&env.pilots),
        &opts,
    )
    .map_err(|e| e.to_string())?;
    if rep.is_exit_ready() {
        Ok(())
    } else {
        let blockers: Vec<String> = rep
            .blocking
            .iter()
            .map(|b| format!("{}:{}", b.gate_id, b.reason))
            .collect();
        Err(format!(
            "{} ledger rehearsal at {target_ms} returned not-ready: [{}]",
            bet.id,
            blockers.join(", ")
        ))
    }
}

/// Check that every one of the 37 program bets (`BET-01`..`BET-37`) has a verified route to exit
/// (`N40-32` §4).
///
/// - `reference_milestone = "M0"`: missing M1 ledger groups (`N40-24`..`N40-26`, `N40-28`,
///   `N40-29`) are reported as `Pending { ledger_bead }` (not a failure before M1 exit); M0
///   groups (`N40-23`, `N40-27`) MUST be present.
/// - `reference_milestone >= "M1"` (e.g. `"M1"`): any missing ledger group is a `Failed` error.
pub fn check_bet_coverage(
    register: &Register,
    bets: &BetRegister,
    reference_milestone: &str,
    milestones: Option<&MilestoneRegistry>,
    controls: &Controls,
    pilots: Option<&PilotRegister>,
) -> BetCoverageReport {
    let ref_ord = parse_milestone_ord(reference_milestone).unwrap_or(0);
    let mut entries = BTreeMap::new();
    let mut total = 0usize;

    for bet in &bets.bets {
        if !is_base_bet(bet) || bet.milestones.is_empty() {
            continue;
        }
        total += 1;

        if bet.id == "BET-12" {
            entries.insert(
                bet.id.clone(),
                BetCoverageStatus::ScheduleException {
                    reason: "BET-12 schedule gate re-plan pause stops M1 by design".to_owned(),
                },
            );
            continue;
        }

        if bet.kill_gates.is_empty() {
            if bet.no_kill_consequence.trim().is_empty() {
                entries.insert(
                    bet.id.clone(),
                    BetCoverageStatus::Failed {
                        detail: format!(
                            "{} has no kill gate and empty no_kill_consequence",
                            bet.id
                        ),
                    },
                );
            } else {
                let route = fallback_row_covers_bet(register, bet).unwrap_or_else(|| {
                    format!("written consequence: {}", bet.no_kill_consequence.trim())
                });
                entries.insert(bet.id.clone(), BetCoverageStatus::Covered { route });
            }
            continue;
        }

        // Check whether every kill gate of `bet` is committed in `register`.
        let mut missing: Vec<(String, Option<&'static str>)> = Vec::new();
        for kid in &bet.kill_gates {
            if register.get(kid).filter(|g| g.is_kill()).is_none() {
                missing.push((kid.clone(), ledger_group_for_kill(kid)));
            }
        }

        if !missing.is_empty() {
            // If before M1 exit and every missing kill belongs to an M1 ledger group -> Pending.
            let all_m1_pending = ref_ord < 1
                && missing
                    .iter()
                    .all(|(_, grp)| grp.is_some_and(|g| !is_m0_ledger_group(g)));
            if all_m1_pending {
                let bead = missing
                    .iter()
                    .filter_map(|(_, grp)| *grp)
                    .next()
                    .unwrap_or("N40-24")
                    .to_owned();
                entries.insert(
                    bet.id.clone(),
                    BetCoverageStatus::Pending { ledger_bead: bead },
                );
            } else {
                let detail = missing
                    .iter()
                    .map(|(kid, grp)| format!("{kid} (group {})", grp.unwrap_or("unknown")))
                    .collect::<Vec<_>>()
                    .join(", ");
                entries.insert(
                    bet.id.clone(),
                    BetCoverageStatus::Failed {
                        detail: format!("missing kill row(s) at {reference_milestone}: {detail}"),
                    },
                );
            }
            continue;
        }

        // All kill rows exist in `register`: verify via fallback row or ledger rehearsal!
        if let Some(route) = fallback_row_covers_bet(register, bet) {
            entries.insert(bet.id.clone(), BetCoverageStatus::Covered { route });
        } else {
            match rehearse_bet_from_ledger(register, bet, milestones, controls, pilots) {
                Ok(()) => {
                    entries.insert(
                        bet.id.clone(),
                        BetCoverageStatus::Covered {
                            route: format!("ledger rehearsal ({})", bet.kill_gates.join(", ")),
                        },
                    );
                }
                Err(detail) => {
                    entries.insert(bet.id.clone(), BetCoverageStatus::Failed { detail });
                }
            }
        }
    }

    BetCoverageReport {
        reference_milestone: reference_milestone.to_owned(),
        total_bets_checked: total,
        entries,
    }
}

/// Rehearse the one intentional exception (`N40-32` §4 & Test plan): a `not met` (`Status::Fail`)
/// schedule gate `GATE-PROG-SCHEDULE` (`BET-12`) has no kill gate and makes M1 `not-ready` by
/// design.
pub fn rehearse_m1_schedule_gate_exception(
    live_register: &Register,
    milestones: Option<&MilestoneRegistry>,
    controls: &Controls,
    pilots: Option<&PilotRegister>,
) -> Result<ExitReport, ExitQueryError> {
    let mut env = build_synthetic_passing_env(live_register, "M1", controls, pilots);
    let _ = mark_gate_part_fail(&mut env.register, "GATE-PROG-SCHEDULE", "M1");
    let opts = ExitQueryOptions {
        exit_commit: Some(REHEARSAL_COMMIT.to_owned()),
        live_evidence: Some(env.live_evidence),
        live_adrs: Some(env.live_adrs),
        ancestor_commits: Some(env.ancestor_commits),
        demonstration_receipts_present: Some(true),
        ..ExitQueryOptions::default()
    };
    query_exit_in_memory(
        "M1",
        &env.register,
        milestones,
        &env.controls,
        &[],
        Some(&env.pilots),
        &opts,
    )
}

/// Helper for `RC-49` negative control: build a copy of `live_register` with a synthetic
/// device-only gate added to M2 (no CPU tier, not listed in `m2-no-gpu`) so `m2_no_gpu` MUST
/// fail and name it with `device-only-gate-in-m2`.
#[must_use]
pub fn plant_device_only_gate_in_m2(live_register: &Register, gate_id: &str) -> Register {
    let mut reg = live_register.clone();
    reg.gates.push(GateRow {
        id: gate_id.to_owned(),
        kind: Some(Kind::Convergence),
        section: "21.24".to_owned(),
        consumers: Vec::new(),
        sources: Vec::new(),
        recurring: false,
        needs: Needs::Simulator,
        blocks_exit: true,
        claim: Some(Claim::Performance),
        claim_id: Some(gate_id.to_owned()),
        threshold: Some("Planted device-only M2 gate (RC-49)".to_owned()),
        milestone: Some("M2".to_owned()),
        tier: vec!["G1:cuda".to_owned()],
        controls: Vec::new(),
        parts: vec![synthetic_not_run_part("M2", None)],
        admission: AdmissionFields::default(),
        kill: KillFields::default(),
    });
    reg
}

/// Build a canonical D0 JSON summary string for one [`RehearsalOutcome`] (for E2E logging).
#[must_use]
pub fn rehearsal_summary_json(outcome: &RehearsalOutcome) -> String {
    let mut out = String::new();
    out.push_str("{\n");
    push_json_str(&mut out, "row_id", &outcome.row_id, true);
    push_json_str(&mut out, "milestone", &outcome.milestone, true);
    push_json_str(&mut out, "failure", &outcome.row.failure, true);
    push_json_str(&mut out, "exit_with", &outcome.row.exit_with, true);
    push_json_str(&mut out, "lost", &outcome.row.lost, true);
    push_json_str(
        &mut out,
        "verdict_with_decision",
        outcome.with_decision.verdict.as_str(),
        true,
    );
    push_json_str(
        &mut out,
        "verdict_without_decision",
        outcome.without_decision.verdict.as_str(),
        true,
    );
    push_json_str_array(&mut out, "gates_failed", &outcome.gates_failed, true);
    push_json_str_array(
        &mut out,
        "decisions_recorded",
        &outcome.decisions_recorded,
        true,
    );
    push_json_str_array(&mut out, "pending", &outcome.pending_labels(), true);
    push_json_str_array(
        &mut out,
        "device_only_m2_blockers",
        &outcome.device_only_m2_blockers,
        true,
    );
    let diag = outcome.diagnostic_reason.as_deref().unwrap_or("");
    push_json_str(&mut out, "diagnostic_reason", diag, false);
    out.push_str("}\n");
    out
}

fn push_json_escaped(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn push_json_str(out: &mut String, key: &str, val: &str, comma: bool) {
    out.push_str("  ");
    push_json_escaped(out, key);
    out.push_str(": ");
    push_json_escaped(out, val);
    if comma {
        out.push(',');
    }
    out.push('\n');
}

fn push_json_str_array(out: &mut String, key: &str, vals: &[String], comma: bool) {
    out.push_str("  ");
    push_json_escaped(out, key);
    out.push_str(": [");
    for (i, v) in vals.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        push_json_escaped(out, v);
    }
    out.push(']');
    if comma {
        out.push(',');
    }
    out.push('\n');
}
