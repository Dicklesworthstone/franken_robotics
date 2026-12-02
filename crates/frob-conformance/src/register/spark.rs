#![deny(unsafe_code)]

//! Spark chapter gate register (`N21c-32`, §21.24, §21.26, §40).
//!
//! Supplies the Spark chapter's side of the 16 Spark convergence gates
//! (`GATE-SPARK-00`..`GATE-SPARK-14` and `GATE-SPARK-23`), the 8 Spark kill gates
//! (`KILL-KIR`, `KILL-BUCKET`, `KILL-D1`, `KILL-METAL`, `KILL-FLEET`,
//! `KILL-SPECIALIZE`, `KILL-MEGA`, `KILL-SLOT`), the 15-mechanism Spark register,
//! the six chapter registry checks (`(0)`..`(5)`), and deterministic D0 status
//! reporting via `frob_core::canon`.
//!
//! This module creates no gate record and no kill record: `registries/gates.toml`
//! (`N40-02`, `N40-10`, `N40-24`, `N40-27`) remains the sole authoritative record
//! store. Where chapter prose and the register ever diverge, the register governs
//! (`N40-01` rule 4) and the divergence is reported as a finding.
//!
//! Standing rules: zero `unsafe`, zero stdout/stderr printing (L-7), pure `std` +
//! `frob-core`, deterministic class D0.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use frob_core::canon::{self, CanonError, Canonical, Value as CanonValue};
use frob_core::contract::{GateDecl, GateRole, read_gate_decls};
use frob_core::testkit::registry::Controls;

use super::kill::{KillOutcome, decisions_in_force, effective_fallback_text};
use super::row::{Claim, Status};
use super::validate::{GateRow, Part, Register};

/// Canonical marker start for the generated Spark mechanism register in `CONTRACT.md`.
pub const MECHANISM_TABLE_START: &str = "<!-- frob:spark-mechanisms:start -->";
/// Canonical marker end for the generated Spark mechanism register in `CONTRACT.md`.
pub const MECHANISM_TABLE_END: &str = "<!-- frob:spark-mechanisms:end -->";
/// Crate contract path holding the Spark chapter owner `[[gate]]` declarations.
pub const SPARK_CONTRACT_TOML_REL: &str = "crates/frob-kernels/contract.toml";
/// Crate contract document holding the generated Spark mechanism register table.
pub const SPARK_CONTRACT_MD_REL: &str = "crates/frob-kernels/CONTRACT.md";

/// The 16 Spark chapter convergence gate identifiers (in canonical specification order).
pub const SPARK_GATE_IDS: &[&str] = &[
    "GATE-SPARK-00",
    "GATE-SPARK-01",
    "GATE-SPARK-02",
    "GATE-SPARK-03",
    "GATE-SPARK-04",
    "GATE-SPARK-05",
    "GATE-SPARK-06",
    "GATE-SPARK-07",
    "GATE-SPARK-08",
    "GATE-SPARK-09",
    "GATE-SPARK-10",
    "GATE-SPARK-11",
    "GATE-SPARK-12",
    "GATE-SPARK-13",
    "GATE-SPARK-14",
    "GATE-SPARK-23",
];

/// The 8 Spark chapter kill gate identifiers (in canonical specification order).
pub const SPARK_KILL_IDS: &[&str] = &[
    "KILL-KIR",
    "KILL-BUCKET",
    "KILL-D1",
    "KILL-METAL",
    "KILL-FLEET",
    "KILL-SPECIALIZE",
    "KILL-MEGA",
    "KILL-SLOT",
];

/// Chapter-side specification of one Spark convergence gate (`N21c-32` + round-4 notes 1 & 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SparkGateSpec {
    pub id: &'static str,
    pub claim: Claim,
    pub earliest: &'static str,
    pub measured_by: &'static [&'static str],
    pub recorder: &'static str,
    pub is_frontier: bool,
    pub threshold: &'static str,
}

/// Chapter-side specification of one Spark kill gate (`N21c-32` + round-4 note 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SparkKillSpec {
    pub id: &'static str,
    pub decided_milestone: &'static str,
    pub decided_by: &'static [&'static str],
    pub measurement_beads: &'static [&'static str],
    pub spark_role: GateRole,
    pub governing_chapter: &'static str,
    pub notes: &'static str,
}

/// One row of the 15-mechanism Spark register (`N21c-32`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SparkMechanismRow {
    pub mechanism: &'static str,
    pub owner: &'static str,
    pub verbs: &'static str,
    pub test: &'static str,
    pub gates: &'static [&'static str],
    pub kill_gate: Option<&'static str>,
}

/// All 16 Spark convergence gate specifications (incorporating polishing round-4 notes 1 & 2).
pub const SPARK_GATE_SPECS: &[SparkGateSpec] = &[
    SparkGateSpec {
        id: "GATE-SPARK-00",
        claim: Claim::KnownAnswer,
        earliest: "M0",
        measured_by: &["BD-020"],
        recorder: "BD-020",
        is_frontier: false,
        threshold: "One dialect source for `K-cay-step` compiles and runs on CUDA (`trj`) and on Metal (the Mac) and matches the Rust reference inside its class.",
    },
    SparkGateSpec {
        id: "GATE-SPARK-01",
        claim: Claim::KnownAnswer,
        earliest: "M0",
        measured_by: &["BD-017", "N21b-40"],
        recorder: "N21b-40",
        is_frontier: false,
        threshold: "IEEE probe per device family: exhaustive bit comparison of `f32` square root and reciprocal over all 2^32 inputs; 10^9 sampled operand pairs for +, -, *, / including subnormal and overflow edges; the contraction detector; subnormal and NaN behaviour recorded. The outcome sets each device's best attainable determinism class.",
    },
    SparkGateSpec {
        id: "GATE-SPARK-02",
        claim: Claim::Fidelity,
        earliest: "M2",
        measured_by: &["BD-176", "BD-177", "N21b-35"],
        recorder: "N21b-35",
        is_frontier: false,
        threshold: "Every M2 kernel and the full step agree between `batch-cpu` (`f32`) and each device inside the declared class: bit-equal for class D1; for class D3 at most 4 ulp per kernel output, statistical equivalence of 1,000-step rollouts, and the decision-level test.",
    },
    SparkGateSpec {
        id: "GATE-SPARK-03",
        claim: Claim::Performance,
        earliest: "M2",
        measured_by: &["BD-217"],
        recorder: "BD-217",
        is_frontier: false,
        threshold: "The CUDA throughput rows inside their tolerances, with the disclosure block and the paired lower bound.",
    },
    SparkGateSpec {
        id: "GATE-SPARK-04",
        claim: Claim::Performance,
        earliest: "M2",
        measured_by: &["BD-217"],
        recorder: "BD-217",
        is_frontier: false,
        threshold: "Metal throughput at least 25% of one RTX 4090 at matched settings on the M5 Ultra (BET-09), reported beside an incumbent with a Metal path measured on the same machine.",
    },
    SparkGateSpec {
        id: "GATE-SPARK-05",
        claim: Claim::KnownAnswer,
        earliest: "M2",
        measured_by: &["BD-179", "N21bp2-01"],
        recorder: "N21bp2-01",
        is_frontier: false,
        threshold: "Precision battery: over 10^6 steps, group-membership error within 4 ulp, closure and contact violations inside their envelopes, energy-ledger residual under 10^-4 relative, at distances up to 1 km from the origin.",
    },
    SparkGateSpec {
        id: "GATE-SPARK-06",
        claim: Claim::KnownAnswer,
        earliest: "M2",
        measured_by: &["BD-175", "N21b-25"],
        recorder: "N21b-25",
        is_frontier: false,
        threshold: "Cancellation and fault injection: every injected fault yields its typed refusal, no leaked device memory after 10^3 cancel cycles, and the drain report is executor-minted.",
    },
    SparkGateSpec {
        id: "GATE-SPARK-07",
        claim: Claim::KnownAnswer,
        earliest: "M0",
        measured_by: &["BD-029", "N21c-06"],
        recorder: "N21c-06",
        is_frontier: false,
        threshold: "Fingerprints of both machines are complete (every field measured, or `unavailable` with a reason), repeatable (two runs agree on every discrete field and within 5% on every rate), and reproduce the starting values.",
    },
    SparkGateSpec {
        id: "GATE-SPARK-08",
        claim: Claim::KnownAnswer,
        earliest: "M0",
        measured_by: &["BD-030", "N21b-40"],
        recorder: "N21b-40",
        is_frontier: false,
        threshold: "Exact and guarded kernels pass the boundary corpus and the strict-predicate case on `batch-cpu`, both RTX 4090 and Metal, with identical bytes; the guarded kernel's fallback fraction is reported.",
    },
    SparkGateSpec {
        id: "GATE-SPARK-09",
        claim: Claim::KnownAnswer,
        earliest: "M2",
        measured_by: &["BD-178", "N21b-31"],
        recorder: "N21b-31",
        is_frontier: false,
        threshold: "For every stage, withholding its device kernel under a strict request yields the refusal with zero worlds stepped; receipt counters for transfers and synchronizations match an instrumented shim within one count.",
    },
    SparkGateSpec {
        id: "GATE-SPARK-10",
        claim: Claim::Performance,
        earliest: "M2",
        measured_by: &["BD-183"],
        recorder: "BD-183",
        is_frontier: false,
        threshold: "Per-world parameter variants cost at most 5% against identical worlds at 8,192 worlds; 256 topology variants of one bucket run on one captured graph with zero compiles after warm-up; a mixed batch of three body plans reaches at least 0.70 of the harmonic mean of its homogeneous rates; admitting a variant into a free slot changes no other world's digest.",
    },
    SparkGateSpec {
        id: "GATE-SPARK-11",
        claim: Claim::KnownAnswer,
        earliest: "M2",
        measured_by: &["BD-173", "N21b-14"],
        recorder: "N21b-14",
        is_frontier: false,
        threshold: "Allocated device bytes are flat over 10^6 steps; a warm start loads every kernel with zero compiler invocations; each cache control is caught.",
    },
    SparkGateSpec {
        id: "GATE-SPARK-12",
        claim: Claim::KnownAnswer,
        earliest: "M2",
        measured_by: &["BD-172", "BD-174", "N21b-26"],
        recorder: "N21b-26",
        is_frontier: false,
        threshold: "Zero graph captures after warm-up and zero synchronizations inside a chunk; no pool memory leaked after 10^3 cancel cycles; 10^5 snapshot reads each match the digest emitted for their epoch; the commit-fence known answer holds under 10^3 injected faults.",
    },
    SparkGateSpec {
        id: "GATE-SPARK-13",
        claim: Claim::Performance,
        earliest: "M4",
        measured_by: &["BD-370"],
        recorder: "BD-370",
        is_frontier: true,
        threshold: "[F] On the standard campaign, the paired lower bound of the speedup of two machines over the better single machine is at least 1.3; at most 1 GB crosses per campaign-hour; no forbidden transfer class crosses.",
    },
    SparkGateSpec {
        id: "GATE-SPARK-14",
        claim: Claim::Performance,
        earliest: "M4",
        measured_by: &["BD-371"],
        recorder: "BD-371",
        is_frontier: true,
        threshold: "[F] A specialized kernel is bit-identical to its generic kernel and at least 1.2 times as fast on the whole step, with compile time at most 60 s.",
    },
    SparkGateSpec {
        id: "GATE-SPARK-23",
        claim: Claim::KnownAnswer,
        earliest: "M2",
        measured_by: &["N21c-43"],
        recorder: "N21c-43",
        is_frontier: false,
        threshold: "On CUDA and on Metal a histogram run of 10^10 increments, concentrated in one bin, matches a CPU `u64` reference in every bin; the boundary plan is refused and its neighbour admitted; the dialect lint finds no 64-bit atomic in any kernel source; the two-limb reduce matches `u64` addition on 10^6 random pairs.",
    },
];

/// All 8 Spark kill-gate specifications (incorporating round-4 note 2 for `KILL-D1`).
pub const SPARK_KILL_SPECS: &[SparkKillSpec] = &[
    SparkKillSpec {
        id: "KILL-KIR",
        decided_milestone: "M2",
        decided_by: &["BD-221"],
        measurement_beads: &["BD-221"],
        spark_role: GateRole::Owner,
        governing_chapter: "Spark (§21)",
        notes: "Fallback: hand-written Rust/dialect arithmetic bound by differential tests.",
    },
    SparkKillSpec {
        id: "KILL-BUCKET",
        decided_milestone: "M2",
        decided_by: &["BD-171", "BD-186"],
        measurement_beads: &["BD-183"],
        spark_role: GateRole::Owner,
        governing_chapter: "Population (governing); Spark GATE-SPARK-10 mixed-batch precondition",
        notes: "At most nine padded per-family templates scheduled in turn.",
    },
    SparkKillSpec {
        id: "KILL-D1",
        decided_milestone: "M2",
        decided_by: &["N21b-34"],
        measurement_beads: &["BD-017", "BD-176", "N21b-35"],
        spark_role: GateRole::Owner,
        governing_chapter: "Spark (§21)",
        notes: "Device family becomes class D2 for itself and D3 against others (round-4 note 2).",
    },
    SparkKillSpec {
        id: "KILL-METAL",
        decided_milestone: "M2",
        decided_by: &["N21b-08"],
        measurement_beads: &["BD-217"],
        spark_role: GateRole::Owner,
        governing_chapter: "Spark (§21)",
        notes: "Metal becomes development/replay tier; CUDA is training tier; Mac trains on batch-cpu.",
    },
    SparkKillSpec {
        id: "KILL-FLEET",
        decided_milestone: "M4",
        decided_by: &["N21c-11", "BD-370"],
        measurement_beads: &["N21c-10", "BD-370"],
        spark_role: GateRole::Owner,
        governing_chapter: "Spark (§21)",
        notes: "Machines run standalone via ordinary job.* verbs; seeds-only rule stays.",
    },
    SparkKillSpec {
        id: "KILL-SPECIALIZE",
        decided_milestone: "M4",
        decided_by: &["N21c-18", "BD-371"],
        measurement_beads: &["BD-371"],
        spark_role: GateRole::Owner,
        governing_chapter: "Spark (§21; profile clause readable at M2)",
        notes: "Data-driven kernels only; derivation stays for correctness, certificates, CPU derivatives.",
    },
    SparkKillSpec {
        id: "KILL-MEGA",
        decided_milestone: "M8",
        decided_by: &["N21c-22"],
        measurement_beads: &["N21c-21"],
        spark_role: GateRole::Owner,
        governing_chapter: "Spark (§21)",
        notes: "Staged step plan remains design of record.",
    },
    SparkKillSpec {
        id: "KILL-SLOT",
        decided_milestone: "M3",
        decided_by: &["BD-295"],
        measurement_beads: &["BD-295"],
        spark_role: GateRole::Consumer,
        governing_chapter: "Daemon/Tether (owner); Spark GATE-SPARK-15 kernel-level precondition",
        notes: "Fallback: one environment per job, queued (frobd --dispatch=per-job).",
    },
];

/// All 15 mechanisms of the Spark chapter (`N21c-32`).
pub const SPARK_MECHANISMS: &[SparkMechanismRow] = &[
    SparkMechanismRow {
        mechanism: "Shared-dialect skeletons",
        owner: "`frob-kernels`, annexes",
        verbs: "`spark.check`",
        test: "one source, three backends",
        gates: &["GATE-SPARK-00", "GATE-SPARK-02"],
        kill_gate: None,
    },
    SparkMechanismRow {
        mechanism: "Derived arithmetic and the IR",
        owner: "`frob-kir`, `derive/frob-derive`",
        verbs: "`prove.kernel`",
        test: "emitted Rust against the symbolic system and dual numbers",
        gates: &["GATE-SPARK-02"],
        kill_gate: Some("KILL-KIR"),
    },
    SparkMechanismRow {
        mechanism: "Exact and guarded kernels",
        owner: "`frob-kernels`, annexes",
        verbs: "`spark.probe`",
        test: "boundary corpus",
        gates: &["GATE-SPARK-08"],
        kill_gate: None,
    },
    SparkMechanismRow {
        mechanism: "CUDA backend, graphs, pools",
        owner: "`frob-spark-cuda`",
        verbs: "`spark.precompile`, `sim.run`",
        test: "capture and leak counters",
        gates: &["GATE-SPARK-03", "GATE-SPARK-12"],
        kill_gate: None,
    },
    SparkMechanismRow {
        mechanism: "Metal backend, readback rules",
        owner: "`frob-spark-metal`",
        verbs: "`sim.run`",
        test: "commit fence under faults",
        gates: &["GATE-SPARK-04", "GATE-SPARK-12"],
        kill_gate: Some("KILL-METAL"),
    },
    SparkMechanismRow {
        mechanism: "Arena, leases, kernel cache",
        owner: "`frob-kernels`, annexes",
        verbs: "`spark.cache`, `spark.place`",
        test: "flat allocation, cache controls",
        gates: &["GATE-SPARK-11"],
        kill_gate: None,
    },
    SparkMechanismRow {
        mechanism: "Variants and buckets",
        owner: "`frob-phylum`, annexes",
        verbs: "`sim.run`, `spark.place`",
        test: "slot and capacity invariance",
        gates: &["GATE-SPARK-10", "GATE-SPARK-15"],
        kill_gate: Some("KILL-BUCKET"),
    },
    SparkMechanismRow {
        mechanism: "Slot dispatch",
        owner: "`frobd` (daemon)",
        verbs: "`job.*`",
        test: "co-tenancy digests",
        gates: &["GATE-SPARK-15"],
        kill_gate: Some("KILL-SLOT"),
    },
    SparkMechanismRow {
        mechanism: "Placement planner and receipts",
        owner: "`frob-kernels`, `frob-verbs`",
        verbs: "`spark.place`",
        test: "withheld kernel",
        gates: &["GATE-SPARK-09"],
        kill_gate: None,
    },
    SparkMechanismRow {
        mechanism: "CPU-versus-device check",
        owner: "`frob-kernels`, `frob-verbs`",
        verbs: "`spark.check`",
        test: "planted divergence",
        gates: &["GATE-SPARK-02"],
        kill_gate: Some("KILL-D1"),
    },
    SparkMechanismRow {
        mechanism: "Hardware fingerprint",
        owner: "`frob-kernels`, `frob-verbs`",
        verbs: "`spark.fingerprint`, `spark.devices`",
        test: "repeatability",
        gates: &["GATE-SPARK-07"],
        kill_gate: None,
    },
    SparkMechanismRow {
        mechanism: "Roles and seeds-only transfer",
        owner: "`frob-fleet`, `frob-verbs`",
        verbs: "`fleet.status`",
        test: "scene identity across machines",
        gates: &["GATE-SPARK-13"],
        kill_gate: None,
    },
    SparkMechanismRow {
        mechanism: "Fleet scheduler",
        owner: "`frob-fleet`, `frob-verbs`",
        verbs: "`fleet.plan`",
        test: "phase-ledger pilot",
        gates: &["GATE-SPARK-13"],
        kill_gate: Some("KILL-FLEET"),
    },
    SparkMechanismRow {
        mechanism: "Specialized kernels",
        owner: "`frob-kernels`, annexes",
        verbs: "`spark.precompile`",
        test: "bit identity",
        gates: &["GATE-SPARK-14"],
        kill_gate: Some("KILL-SPECIALIZE"),
    },
    SparkMechanismRow {
        mechanism: "Fused step kernel",
        owner: "`frob-spark-cuda`, `frob-spark-metal`",
        verbs: "`sim.run` (flag)",
        test: "digests unchanged; the pilot",
        gates: &[],
        kill_gate: Some("KILL-MEGA"),
    },
];

/// Closed finding reasons emitted by [`check_spark_register`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SparkFindingKind {
    MissingRecord,
    DuplicateRecord,
    WrongKind,
    MissingControls,
    UnassignedTier,
    MissingDeclaration,
    DuplicateDeclaration,
    DeclarationRoleMismatch,
    DeclarationClaimMismatch,
    DeclarationPartsMismatch,
    DeclarationMeasuredByMismatch,
    ClaimMismatch,
    PassMissingRecord,
    MeasuredEqualsThreshold,
    DanglingControl,
    UncaughtControl,
    BlankAfterMilestone,
    KillMissingAdr,
    KillDeferredIncomplete,
    KillNotFiredMissingReceipt,
    KillMissingFallback,
}

impl SparkFindingKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MissingRecord => "missing-record",
            Self::DuplicateRecord => "duplicate-record",
            Self::WrongKind => "wrong-kind",
            Self::MissingControls => "missing-controls",
            Self::UnassignedTier => "unassigned-tier",
            Self::MissingDeclaration => "missing-declaration",
            Self::DuplicateDeclaration => "duplicate-declaration",
            Self::DeclarationRoleMismatch => "declaration-role-mismatch",
            Self::DeclarationClaimMismatch => "declaration-claim-mismatch",
            Self::DeclarationPartsMismatch => "declaration-parts-mismatch",
            Self::DeclarationMeasuredByMismatch => "declaration-measured-by-mismatch",
            Self::ClaimMismatch => "claim-mismatch",
            Self::PassMissingRecord => "pass-missing-record",
            Self::MeasuredEqualsThreshold => "measured-equals-threshold",
            Self::DanglingControl => "dangling-control",
            Self::UncaughtControl => "uncaught-control",
            Self::BlankAfterMilestone => "blank-after-milestone",
            Self::KillMissingAdr => "kill-missing-adr",
            Self::KillDeferredIncomplete => "kill-deferred-incomplete",
            Self::KillNotFiredMissingReceipt => "kill-not-fired-missing-receipt",
            Self::KillMissingFallback => "kill-missing-fallback",
        }
    }
}

/// One deterministic finding from the Spark chapter registry checks `(0)`..`(5)`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SparkFinding {
    pub id: String,
    pub check: u8,
    pub kind: SparkFindingKind,
    pub detail: String,
}

/// Rendered status of one Spark convergence gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SparkGateStatusRow {
    pub id: String,
    pub claim: String,
    pub earliest: String,
    pub state: String,
    pub measured: String,
    pub threshold: String,
    pub commit: String,
    pub fingerprint: String,
    pub seed: String,
    pub tier: Vec<String>,
    pub controls: Vec<String>,
    pub measured_by: Vec<String>,
    pub recorder: String,
}

/// Rendered status of one Spark kill gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SparkKillStatusRow {
    pub id: String,
    pub decided_milestone: String,
    pub decided_by: Vec<String>,
    pub spark_role: String,
    pub state: String,
    pub adr: String,
    pub fallback: String,
    pub ledger_pending: bool,
}

/// Complete deterministic status report for the Spark gate register (`N21c-32`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SparkStatusReport {
    pub ok: bool,
    pub gate_count: usize,
    pub kill_count: usize,
    pub mechanism_count: usize,
    pub gates: Vec<SparkGateStatusRow>,
    pub kills: Vec<SparkKillStatusRow>,
    pub findings: Vec<SparkFinding>,
}

impl SparkStatusReport {
    /// Render canonical D0 JSON via `frob_core::canon`.
    pub fn to_canonical_json(&self) -> Result<String, CanonError> {
        let bytes = canon::to_canonical(self)?;
        Ok(bytes.as_str().to_owned())
    }
}

impl Canonical for SparkStatusReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.array("findings", |arr| {
                for f in &self.findings {
                    arr.push_object(|fo| {
                        fo.int53("check", i64::from(f.check))?;
                        fo.str("detail", &f.detail)?;
                        fo.str("id", &f.id)?;
                        fo.str("kind", f.kind.as_str())?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.int53("gate_count", self.gate_count as i64)?;
            o.array("gates", |arr| {
                for g in &self.gates {
                    arr.push_object(|go| {
                        go.str("claim", &g.claim)?;
                        go.str("commit", &g.commit)?;
                        go.array("controls", |ca| {
                            for c in &g.controls {
                                ca.push_str(c);
                            }
                            Ok(())
                        })?;
                        go.str("earliest", &g.earliest)?;
                        go.str("fingerprint", &g.fingerprint)?;
                        go.str("id", &g.id)?;
                        go.str("measured", &g.measured)?;
                        go.array("measuring_beads", |ma| {
                            for b in &g.measured_by {
                                ma.push_str(b);
                            }
                            Ok(())
                        })?;
                        go.str("recorder", &g.recorder)?;
                        go.str("seed", &g.seed)?;
                        go.str("state", &g.state)?;
                        go.str("threshold", &g.threshold)?;
                        go.array("tier", |ta| {
                            for t in &g.tier {
                                ta.push_str(t);
                            }
                            Ok(())
                        })?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.int53("kill_count", self.kill_count as i64)?;
            o.array("kills", |arr| {
                for k in &self.kills {
                    arr.push_object(|ko| {
                        ko.str("adr", &k.adr)?;
                        ko.array("decided_by", |da| {
                            for b in &k.decided_by {
                                da.push_str(b);
                            }
                            Ok(())
                        })?;
                        ko.str("decided_milestone", &k.decided_milestone)?;
                        ko.str("fallback", &k.fallback)?;
                        ko.str("id", &k.id)?;
                        ko.bool("ledger_pending", k.ledger_pending)?;
                        ko.str("spark_role", &k.spark_role)?;
                        ko.str("state", &k.state)?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.int53("mechanism_count", self.mechanism_count as i64)?;
            o.array("mechanisms", |arr| {
                for m in SPARK_MECHANISMS {
                    arr.push_object(|mo| {
                        mo.array("gates", |ga| {
                            for g in m.gates {
                                ga.push_str(g);
                            }
                            Ok(())
                        })?;
                        mo.str("kill_gate", m.kill_gate.unwrap_or("none"))?;
                        mo.str("mechanism", m.mechanism)?;
                        mo.str("owner", m.owner)?;
                        mo.str("test", m.test)?;
                        mo.str("verbs", m.verbs)?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.bool("ok", self.ok)?;
            Ok(())
        })
    }
}

/// Return the Spark gate spec for `id`, if `id` is one of the 16 Spark convergence gates.
#[must_use]
pub fn spark_gate_spec(id: &str) -> Option<&'static SparkGateSpec> {
    SPARK_GATE_SPECS.iter().find(|s| s.id == id)
}

/// Return the Spark kill spec for `id`, if `id` is one of the 8 Spark kill gates.
#[must_use]
pub fn spark_kill_spec(id: &str) -> Option<&'static SparkKillSpec> {
    SPARK_KILL_SPECS.iter().find(|s| s.id == id)
}

/// Return the Spark gate and kill IDs due at exit milestone `milestone` (`M0`, `M2`, `M3`, `M4`, `M8`).
#[must_use]
pub fn spark_rows_due_at(milestone: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    for spec in SPARK_GATE_SPECS {
        if spec.earliest == milestone {
            out.push(spec.id);
        }
    }
    for spec in SPARK_KILL_SPECS {
        if spec.decided_milestone == milestone {
            out.push(spec.id);
        }
    }
    out
}

/// Render the deterministic 15-row Spark mechanism register Markdown table (between markers).
#[must_use]
pub fn render_mechanism_register_markdown() -> String {
    let mut out = String::new();
    out.push_str(MECHANISM_TABLE_START);
    out.push('\n');
    out.push_str("| Mechanism | Owner | Verb(s) | Test | Gate(s) | Kill gate |\n");
    out.push_str("|---|---|---|---|---|---|\n");
    for row in SPARK_MECHANISMS {
        let gates_col = if row.gates.is_empty() {
            "—".to_owned()
        } else {
            row.gates
                .iter()
                .map(|g| format!("`{g}`"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let kill_col = match row.kill_gate {
            Some(k) => format!("`{k}`"),
            None => "—".to_owned(),
        };
        out.push_str("| ");
        out.push_str(row.mechanism);
        out.push_str(" | ");
        out.push_str(row.owner);
        out.push_str(" | ");
        out.push_str(row.verbs);
        out.push_str(" | ");
        out.push_str(row.test);
        out.push_str(" | ");
        out.push_str(&gates_col);
        out.push_str(" | ");
        out.push_str(&kill_col);
        out.push_str(" |\n");
    }
    out.push_str(MECHANISM_TABLE_END);
    out
}

/// Extract the `<!-- frob:spark-mechanisms:start --> ... <!-- frob:spark-mechanisms:end -->`
/// block from `contract_md` if both markers exist in order.
#[must_use]
pub fn extract_mechanism_register_block(contract_md: &str) -> Option<&str> {
    let start = contract_md.find(MECHANISM_TABLE_START)?;
    let rest = &contract_md[start..];
    let end_rel = rest.find(MECHANISM_TABLE_END)?;
    let end = start + end_rel + MECHANISM_TABLE_END.len();
    Some(&contract_md[start..end])
}

/// Load all `[[gate]]` declarations from `crates/frob-kernels/contract.toml` under `repo_root`.
pub fn load_spark_declarations(repo_root: &Path) -> Result<Vec<GateDecl>, String> {
    let path = repo_root.join(SPARK_CONTRACT_TOML_REL);
    read_gate_decls(&path).map_err(|e| format!("read {}: {e}", path.display()))
}

fn format_part_spec(part: &Part) -> String {
    match part.scope.as_deref().map(str::trim) {
        Some(sc) if !sc.is_empty() => format!("{}: {sc}", part.milestone),
        _ => format!("{}: whole", part.milestone),
    }
}

fn normalized_threshold_text(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Run the six Spark chapter registry checks `(0)`..`(5)` and build a deterministic D0 report.
///
/// `closed_milestones` names milestones whose exits have already closed (e.g. `["M0"]`),
/// enabling check `(4)` (`no_blank_after_milestone`).
#[must_use]
pub fn check_spark_register(
    register: &Register,
    controls: &Controls,
    decls: &[GateDecl],
    closed_milestones: &BTreeSet<String>,
) -> SparkStatusReport {
    let mut findings: Vec<SparkFinding> = Vec::new();

    // Index register rows by ID and count duplicates across the 24 Spark identifiers.
    let mut rows_by_id: BTreeMap<&str, Vec<&GateRow>> = BTreeMap::new();
    for g in &register.gates {
        rows_by_id.entry(g.id.as_str()).or_default().push(g);
    }

    // Index contract [[gate]] declarations by ID.
    let mut decls_by_id: BTreeMap<&str, Vec<&GateDecl>> = BTreeMap::new();
    for d in decls {
        decls_by_id.entry(d.id.as_str()).or_default().push(d);
    }

    let mut gate_status_rows = Vec::with_capacity(SPARK_GATE_SPECS.len());

    // Checks (0)..(4) over the 16 Spark convergence gates.
    for spec in SPARK_GATE_SPECS {
        let rows = rows_by_id.get(spec.id).map(Vec::as_slice).unwrap_or(&[]);
        if rows.is_empty() {
            findings.push(SparkFinding {
                id: spec.id.to_owned(),
                check: 0,
                kind: SparkFindingKind::MissingRecord,
                detail: format!(
                    "Spark gate `{}` is missing from `registries/gates.toml`",
                    spec.id
                ),
            });
            gate_status_rows.push(SparkGateStatusRow {
                id: spec.id.to_owned(),
                claim: spec.claim.as_str().to_owned(),
                earliest: spec.earliest.to_owned(),
                state: "missing".to_owned(),
                measured: String::new(),
                threshold: spec.threshold.to_owned(),
                commit: String::new(),
                fingerprint: String::new(),
                seed: String::new(),
                tier: Vec::new(),
                controls: Vec::new(),
                measured_by: spec.measured_by.iter().map(|s| (*s).to_owned()).collect(),
                recorder: spec.recorder.to_owned(),
            });
            continue;
        }
        if rows.len() > 1 {
            findings.push(SparkFinding {
                id: spec.id.to_owned(),
                check: 0,
                kind: SparkFindingKind::DuplicateRecord,
                detail: format!(
                    "Spark gate `{}` appears {} times in `registries/gates.toml` (expected 1)",
                    spec.id,
                    rows.len()
                ),
            });
        }
        let row = rows[0];

        if row.is_kill() {
            findings.push(SparkFinding {
                id: spec.id.to_owned(),
                check: 0,
                kind: SparkFindingKind::WrongKind,
                detail: format!("Spark convergence gate `{}` has kind=kill", spec.id),
            });
        }

        // Check (0): controls and tier filled in the register row.
        if row.controls.is_empty() {
            findings.push(SparkFinding {
                id: spec.id.to_owned(),
                check: 0,
                kind: SparkFindingKind::MissingControls,
                detail: format!(
                    "Spark gate `{}` has empty `controls` in `registries/gates.toml`",
                    spec.id
                ),
            });
        }
        if row.tier.is_empty()
            || row
                .tier
                .iter()
                .any(|t| t == "unassigned" || t.trim().is_empty())
        {
            findings.push(SparkFinding {
                id: spec.id.to_owned(),
                check: 0,
                kind: SparkFindingKind::UnassignedTier,
                detail: format!(
                    "Spark gate `{}` has unassigned or empty `tier` ({:?}) in `registries/gates.toml`",
                    spec.id, row.tier
                ),
            });
        }

        // Check (1): single claim agreeing with chapter spec.
        match row.claim {
            None => findings.push(SparkFinding {
                id: spec.id.to_owned(),
                check: 1,
                kind: SparkFindingKind::ClaimMismatch,
                detail: format!(
                    "Spark gate `{}` has no claim in `registries/gates.toml`",
                    spec.id
                ),
            }),
            Some(c) if c != spec.claim => findings.push(SparkFinding {
                id: spec.id.to_owned(),
                check: 1,
                kind: SparkFindingKind::ClaimMismatch,
                detail: format!(
                    "Spark gate `{}` register claim `{}` disagrees with Spark table `{}`",
                    spec.id,
                    c.as_str(),
                    spec.claim.as_str()
                ),
            }),
            Some(_) => {}
        }

        // Check (0): exactly one owner [[gate]] declaration agreeing with register record.
        let matching_decls = decls_by_id.get(spec.id).map(Vec::as_slice).unwrap_or(&[]);
        if matching_decls.is_empty() {
            findings.push(SparkFinding {
                id: spec.id.to_owned(),
                check: 0,
                kind: SparkFindingKind::MissingDeclaration,
                detail: format!(
                    "Spark gate `{}` has no owner `[[gate]]` declaration in `{SPARK_CONTRACT_TOML_REL}`",
                    spec.id
                ),
            });
        } else {
            if matching_decls.len() > 1 {
                findings.push(SparkFinding {
                    id: spec.id.to_owned(),
                    check: 0,
                    kind: SparkFindingKind::DuplicateDeclaration,
                    detail: format!(
                        "Spark gate `{}` has {} `[[gate]]` declarations (expected 1)",
                        spec.id,
                        matching_decls.len()
                    ),
                });
            }
            let decl = matching_decls[0];
            if decl.role != GateRole::Owner {
                findings.push(SparkFinding {
                    id: spec.id.to_owned(),
                    check: 0,
                    kind: SparkFindingKind::DeclarationRoleMismatch,
                    detail: format!(
                        "Spark gate `{}` declaration has role `{:?}`, expected `owner`",
                        spec.id, decl.role
                    ),
                });
            }
            if let Some(reg_claim) = row.claim {
                let decl_claim = decl.claim.map(|c| c.as_str()).unwrap_or("");
                if decl_claim != reg_claim.as_str() {
                    findings.push(SparkFinding {
                        id: spec.id.to_owned(),
                        check: 0,
                        kind: SparkFindingKind::DeclarationClaimMismatch,
                        detail: format!(
                            "Spark gate `{}` declaration claim `{decl_claim}` disagrees with register `{}`",
                            spec.id,
                            reg_claim.as_str()
                        ),
                    });
                }
            }
            let reg_parts: Vec<String> = row.parts.iter().map(format_part_spec).collect();
            if decl.milestone_parts != reg_parts {
                findings.push(SparkFinding {
                    id: spec.id.to_owned(),
                    check: 0,
                    kind: SparkFindingKind::DeclarationPartsMismatch,
                    detail: format!(
                        "Spark gate `{}` declaration milestone_parts {:?} disagree with register {:?}",
                        spec.id, decl.milestone_parts, reg_parts
                    ),
                });
            }
            let expected_mb: Vec<String> =
                spec.measured_by.iter().map(|s| (*s).to_owned()).collect();
            if decl.chapter.measured_by != expected_mb {
                findings.push(SparkFinding {
                    id: spec.id.to_owned(),
                    check: 0,
                    kind: SparkFindingKind::DeclarationMeasuredByMismatch,
                    detail: format!(
                        "Spark gate `{}` declaration measured_by {:?} disagree with spec {:?}",
                        spec.id, decl.chapter.measured_by, expected_mb
                    ),
                });
            }
        }

        // Checks (2), (3), (4) over each part of the gate row.
        let reg_threshold_norm = normalized_threshold_text(row.threshold.as_deref().unwrap_or(""));
        let spec_threshold_norm = normalized_threshold_text(spec.threshold);

        for (pidx, part) in row.parts.iter().enumerate() {
            if part.status == Status::Pass {
                // Check (2): measured, commit, fingerprint, seed must be non-empty, and
                // measured must not be textually equal to the threshold target.
                let mut missing = Vec::new();
                if part.measured.trim().is_empty() {
                    missing.push("measured");
                }
                if part.commit.trim().is_empty() {
                    missing.push("commit");
                }
                if part.fingerprint.trim().is_empty() {
                    missing.push("fingerprint");
                }
                if part.seed.trim().is_empty() {
                    missing.push("seed");
                }
                if !missing.is_empty() {
                    findings.push(SparkFinding {
                        id: spec.id.to_owned(),
                        check: 2,
                        kind: SparkFindingKind::PassMissingRecord,
                        detail: format!(
                            "Spark gate `{}` part[{pidx}] has status=pass but missing record field(s): {}",
                            spec.id,
                            missing.join(", ")
                        ),
                    });
                }
                let measured_norm = normalized_threshold_text(&part.measured);
                if !measured_norm.is_empty()
                    && (measured_norm == reg_threshold_norm || measured_norm == spec_threshold_norm)
                {
                    findings.push(SparkFinding {
                        id: spec.id.to_owned(),
                        check: 2,
                        kind: SparkFindingKind::MeasuredEqualsThreshold,
                        detail: format!(
                            "Spark gate `{}` part[{pidx}] measured value repeats the threshold target verbatim",
                            spec.id
                        ),
                    });
                }

                // Check (3): every listed control must exist in controls.toml and have last_seen.caught == true.
                for cid in &row.controls {
                    match controls.get(cid) {
                        None => findings.push(SparkFinding {
                            id: spec.id.to_owned(),
                            check: 3,
                            kind: SparkFindingKind::DanglingControl,
                            detail: format!(
                                "Spark gate `{}` references unregistered control `{cid}`",
                                spec.id
                            ),
                        }),
                        Some(ctrl) => {
                            let caught = ctrl.last_seen.as_ref().is_some_and(|ls| ls.caught);
                            if !caught {
                                findings.push(SparkFinding {
                                    id: spec.id.to_owned(),
                                    check: 3,
                                    kind: SparkFindingKind::UncaughtControl,
                                    detail: format!(
                                        "Spark gate `{}` part[{pidx}] cannot pass while control `{cid}` is uncaught",
                                        spec.id
                                    ),
                                });
                            }
                        }
                    }
                }
            }

            // Also verify controls resolve on non-passing rows (bidirectional hygiene).
            if part.status != Status::Pass {
                for cid in &row.controls {
                    if controls.get(cid).is_none() {
                        findings.push(SparkFinding {
                            id: spec.id.to_owned(),
                            check: 3,
                            kind: SparkFindingKind::DanglingControl,
                            detail: format!(
                                "Spark gate `{}` references unregistered control `{cid}`",
                                spec.id
                            ),
                        });
                    }
                }
            }

            // Check (4): a part whose milestone has closed is never blank; not-run/blocked must explain why.
            if closed_milestones.contains(part.milestone.as_str()) {
                let needs_detail = matches!(part.status, Status::NotRun | Status::Blocked);
                let has_detail = part.detail.as_deref().is_some_and(|d| !d.trim().is_empty())
                    || part
                        .open_question
                        .as_deref()
                        .is_some_and(|q| !q.trim().is_empty());
                if needs_detail && !has_detail {
                    findings.push(SparkFinding {
                        id: spec.id.to_owned(),
                        check: 4,
                        kind: SparkFindingKind::BlankAfterMilestone,
                        detail: format!(
                            "Spark gate `{}` part[{pidx}] (milestone `{}` closed) is `{}` without an explanatory `detail`",
                            spec.id,
                            part.milestone,
                            part.status.as_str()
                        ),
                    });
                }
            }
        }

        let primary = row.parts.first();
        gate_status_rows.push(SparkGateStatusRow {
            id: spec.id.to_owned(),
            claim: row
                .claim
                .map_or_else(|| spec.claim.as_str().to_owned(), |c| c.as_str().to_owned()),
            earliest: row
                .milestone
                .clone()
                .unwrap_or_else(|| spec.earliest.to_owned()),
            state: primary.map_or_else(|| "not-run".to_owned(), |p| p.status.as_str().to_owned()),
            measured: primary.map_or_else(String::new, |p| p.measured.clone()),
            threshold: row
                .threshold
                .clone()
                .unwrap_or_else(|| spec.threshold.to_owned()),
            commit: primary.map_or_else(String::new, |p| p.commit.clone()),
            fingerprint: primary.map_or_else(String::new, |p| p.fingerprint.clone()),
            seed: primary.map_or_else(String::new, |p| p.seed.clone()),
            tier: row.tier.clone(),
            controls: row.controls.clone(),
            measured_by: spec.measured_by.iter().map(|s| (*s).to_owned()).collect(),
            recorder: spec.recorder.to_owned(),
        });
    }

    // Checks (0) and (5) over the 8 Spark kill gates.
    let mut kill_status_rows = Vec::with_capacity(SPARK_KILL_SPECS.len());
    for kspec in SPARK_KILL_SPECS {
        let rows = rows_by_id.get(kspec.id).map(Vec::as_slice).unwrap_or(&[]);
        if rows.is_empty() {
            findings.push(SparkFinding {
                id: kspec.id.to_owned(),
                check: 0,
                kind: SparkFindingKind::MissingRecord,
                detail: format!(
                    "Spark kill gate `{}` is missing from `registries/gates.toml`",
                    kspec.id
                ),
            });
            kill_status_rows.push(SparkKillStatusRow {
                id: kspec.id.to_owned(),
                decided_milestone: kspec.decided_milestone.to_owned(),
                decided_by: kspec.decided_by.iter().map(|s| (*s).to_owned()).collect(),
                spark_role: match kspec.spark_role {
                    GateRole::Owner => "owner".to_owned(),
                    GateRole::Consumer => "consumer".to_owned(),
                },
                state: "ledger row pending".to_owned(),
                adr: String::new(),
                fallback: String::new(),
                ledger_pending: true,
            });
            continue;
        }
        if rows.len() > 1 {
            findings.push(SparkFinding {
                id: kspec.id.to_owned(),
                check: 0,
                kind: SparkFindingKind::DuplicateRecord,
                detail: format!(
                    "Spark kill gate `{}` appears {} times in `registries/gates.toml` (expected 1)",
                    kspec.id,
                    rows.len()
                ),
            });
        }
        let row = rows[0];
        if !row.is_kill() {
            findings.push(SparkFinding {
                id: kspec.id.to_owned(),
                check: 0,
                kind: SparkFindingKind::WrongKind,
                detail: format!("Spark kill gate `{}` does not have kind=kill", kspec.id),
            });
        }

        // For KILL-SLOT, Spark declares `role = "consumer"` in frob-kernels/contract.toml.
        if kspec.spark_role == GateRole::Consumer {
            let matching_decls = decls_by_id.get(kspec.id).map(Vec::as_slice).unwrap_or(&[]);
            match matching_decls {
                [] => findings.push(SparkFinding {
                    id: kspec.id.to_owned(),
                    check: 0,
                    kind: SparkFindingKind::MissingDeclaration,
                    detail: format!(
                        "Spark consumer kill gate `{}` missing `role = \"consumer\"` declaration in `{SPARK_CONTRACT_TOML_REL}`",
                        kspec.id
                    ),
                }),
                [decl] if decl.role != GateRole::Consumer => findings.push(SparkFinding {
                    id: kspec.id.to_owned(),
                    check: 0,
                    kind: SparkFindingKind::DeclarationRoleMismatch,
                    detail: format!(
                        "Spark kill gate `{}` must declare `role = \"consumer\"` (daemon chapter owns it)",
                        kspec.id
                    ),
                }),
                [_] => {}
                many => findings.push(SparkFinding {
                    id: kspec.id.to_owned(),
                    check: 0,
                    kind: SparkFindingKind::DuplicateDeclaration,
                    detail: format!(
                        "Spark kill gate `{}` has {} declarations (expected 1 consumer declaration)",
                        kspec.id,
                        many.len()
                    ),
                }),
            }
        }

        // Check (5): decision entries in force follow N40-03 state machine.
        let in_force = decisions_in_force(row, register);
        let mut state_str = "not-run".to_owned();
        let mut adr_str = String::new();
        let mut fallback_str = row.kill.fallback.clone().unwrap_or_default();

        if !in_force.is_empty() {
            let mut parts_rendered = Vec::new();
            let mut adrs = Vec::new();
            for &entry in in_force.values() {
                if entry.adr.trim().is_empty() {
                    findings.push(SparkFinding {
                        id: kspec.id.to_owned(),
                        check: 5,
                        kind: SparkFindingKind::KillMissingAdr,
                        detail: format!(
                            "kill gate `{}` decision `{}` is missing required ADR",
                            kspec.id,
                            entry.outcome.as_str()
                        ),
                    });
                } else {
                    adrs.push(entry.adr.clone());
                }

                match entry.outcome {
                    KillOutcome::Deferred => {
                        let missing_to = entry
                            .deferred_to
                            .as_deref()
                            .is_none_or(|s| s.trim().is_empty());
                        let missing_reason =
                            entry.reason.as_deref().is_none_or(|s| s.trim().is_empty());
                        if missing_to || missing_reason {
                            findings.push(SparkFinding {
                                id: kspec.id.to_owned(),
                                check: 5,
                                kind: SparkFindingKind::KillDeferredIncomplete,
                                detail: format!(
                                    "kill gate `{}` deferred decision requires both `deferred_to` and `reason`",
                                    kspec.id
                                ),
                            });
                        }
                    }
                    KillOutcome::NotFired => {
                        if entry.receipts.is_empty() {
                            findings.push(SparkFinding {
                                id: kspec.id.to_owned(),
                                check: 5,
                                kind: SparkFindingKind::KillNotFiredMissingReceipt,
                                detail: format!(
                                    "kill gate `{}` not-fired decision requires at least one receipt",
                                    kspec.id
                                ),
                            });
                        }
                    }
                    KillOutcome::Fired => {
                        let eff_fb = effective_fallback_text(row, entry);
                        if eff_fb.trim().is_empty() {
                            findings.push(SparkFinding {
                                id: kspec.id.to_owned(),
                                check: 5,
                                kind: SparkFindingKind::KillMissingFallback,
                                detail: format!(
                                    "kill gate `{}` fired decision has no fallback text to print",
                                    kspec.id
                                ),
                            });
                        } else {
                            fallback_str = eff_fb;
                        }
                    }
                    KillOutcome::NotReached => {}
                }

                let label = match entry.outcome {
                    KillOutcome::Fired => {
                        let fb = effective_fallback_text(row, entry);
                        if fb.is_empty() {
                            "fired".to_owned()
                        } else {
                            format!("fired: {fb}")
                        }
                    }
                    other => other.as_str().to_owned(),
                };
                match entry.scope.as_deref() {
                    Some(sc) => parts_rendered.push(format!("{sc}={label}")),
                    None => parts_rendered.push(label),
                }
            }
            state_str = parts_rendered.join("; ");
            adr_str = adrs.join(", ");
        }

        kill_status_rows.push(SparkKillStatusRow {
            id: kspec.id.to_owned(),
            decided_milestone: kspec.decided_milestone.to_owned(),
            decided_by: kspec.decided_by.iter().map(|s| (*s).to_owned()).collect(),
            spark_role: match kspec.spark_role {
                GateRole::Owner => "owner".to_owned(),
                GateRole::Consumer => "consumer".to_owned(),
            },
            state: state_str,
            adr: adr_str,
            fallback: fallback_str,
            ledger_pending: false,
        });
    }

    findings.sort();
    findings.dedup();

    SparkStatusReport {
        ok: findings.is_empty(),
        gate_count: gate_status_rows.len(),
        kill_count: kill_status_rows.len(),
        mechanism_count: SPARK_MECHANISMS.len(),
        gates: gate_status_rows,
        kills: kill_status_rows,
        findings,
    }
}
