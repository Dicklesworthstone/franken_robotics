//! Fallback ledger, group 2 (`N40-24`): the thirty-five kill gates of the body (Kinesis, Phylum, Traction, Habitat,
//! Sensorium, Spark and the performance program), and the eight rows the group enters by `introduce` amendment
//! (four Traction pilots and four Kinesis pilots, KILL-CLOSUREROW among them by the round-4 review note of slice S-07).
//!
//! [`SEEDS`] is the ledger text of the thirty-five rows, byte for byte; [`INTRODUCED`] the text of the eight
//! `introduce` amendments, counted in none of the thirty-five. [`IDS_PATH`] is the `--live --ids` list of all
//! forty-three with their seed hashes. [`SCOPE_KINDS`] and the seeds' `reread` are step 1a's: the rows decided per
//! scope or more than once. The trigger functions read the numeric triggers at the ledger's thresholds, apart from
//! the tolerances the gates hold (KILL-PARITY's three bands; KILL-SHARD's 1.6 beside GATE-SPARK-20's 1.25; the
//! mixed-batch 0.5 of KILL-PHYLUM and KILL-BUCKET beside the gates' 0.70).
//!
//! Determinism class D0: pure functions over their inputs; prints nothing (rule L-7).

use super::LedgerSeed;
use crate::register::kill::{KillMode, ScopeKind};

/// Repository-relative path of this group's `--live --ids` list (`<KILL-ID> <kill_row_seed_hash>`).
pub const IDS_PATH: &str = "crates/frob-conformance/tests/fixtures/kill_ledger/body.ids";

pub const KILL_FILM: &str = "KILL-FILM";
pub const KILL_ADVECT: &str = "KILL-ADVECT";
pub const KILL_D1: &str = "KILL-D1";
pub const KILL_RESPONSE: &str = "KILL-RESPONSE";
pub const KILL_PROXY: &str = "KILL-PROXY";
pub const KILL_POOL: &str = "KILL-POOL";
pub const KILL_HARDCONTACT: &str = "KILL-HARDCONTACT";
pub const KILL_DRESSING: &str = "KILL-DRESSING";
pub const KILL_PHYLUM: &str = "KILL-PHYLUM";
pub const KILL_BUCKET: &str = "KILL-BUCKET";
pub const KILL_CONTACT: &str = "KILL-CONTACT";

/// The thirty-five seeded rows of the group (`N40-24` step 1), in ledger order.
pub const SEEDS: &[LedgerSeed] = &[
    LedgerSeed {
        id: "KILL-SHADOW",
        section: "16.17",
        consumers: &[],
        trigger: "GATE-FID-07 fails on cost or on coverage after one repair cycle, or no planted defect is detected",
        fallback: "The referee runs at promotion time only, plus an offline audit of sampled snapshots after each run",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-FID-07"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-TREEOP",
        section: "16.6",
        consumers: &[],
        trigger: "Whole-step gain below 1.15 at 64 degrees of freedom on the M2 profile",
        fallback: "The dense factorization everywhere and a cap of 64 degrees of freedom",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-VARIATIONAL",
        section: "16.7",
        consumers: &[],
        trigger: "The implicit solve costs more than twice a semi-implicit step on `batch-cpu`, or the articulated form fails its momentum row after one repair cycle",
        fallback: "The free-body step is kept as a known-answer oracle; every rollout uses the default integrator",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &["PILOT-KIN-07", "GATE-KIN-01"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-FAMILYLANE",
        section: "17.6",
        consumers: &[],
        trigger: "Measured whole-step gain below 1.15 on the mixed workload, or overhead h ≥ f·(1 − 1/r)",
        fallback: "The general masked lane only, with shared structure tables kept",
        decided: "M4",
        mode: KillMode::PilotBeforeFunding,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-FDGRAD",
        section: "17.13",
        consumers: &["28.8"],
        trigger: "The pilot's falsifier fires (variance ratio below 2 at every horizon of 50 steps or more, or sign agreement below 70%), or no end point is confirmed by a specialist",
        fallback: "Rank-based search (CMA-ES, racing); the stencil is kept as a sensitivity report for A-16",
        decided: "M4",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-FDGRAD-01", "GATE-PHYLUM-06"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-PHYLUM",
        section: "17.19",
        consumers: &[],
        trigger: "GATE-PHYLUM-03 fails: below 0.5 of homogeneous throughput on 512 designs, more than eight buckets, or arm B covers at least 95% of the mutation corpus and is faster",
        fallback: "Per-family templates become the engine; cohorts are formed by exact tree with per-design parameter tables; the table-driven path remains for admission and preview on `batch-cpu`",
        decided: "M2",
        mode: KillMode::Exit,
        reads: &["GATE-PHYLUM-03"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-QUOTIENT",
        section: "17.19",
        consumers: &[],
        trigger: "One false quotient survives a repair cycle, or digest classes save less than 5% of dispatches on the campaign corpus",
        fallback: "Orbit representatives only; the digest is kept as a cache key with no claim",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["PILOT-C-22", "GATE-PHYLUM-01"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-CONTACT",
        section: "18.17",
        consumers: &[],
        trigger: "GATE-FID-01 fails on slip or creep after parameter mapping and one repair cycle",
        fallback: "CL-2 becomes the default at a published lower throughput; if that also fails, locomotion claims are restricted to the referee tier and the fast tiers are labeled exploratory",
        decided: "M2",
        mode: KillMode::Exit,
        reads: &["GATE-FID-01"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-FILM",
        section: "18.8",
        consumers: &[],
        trigger: "On the wet-floor battery the film law changes fewer than 10% of episode outcomes against a constant-coefficient patch, or adds more than 5% to step time",
        fallback: "Static condition cards on the lockstep tiers; the law is kept on the transactional profiles for audits",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-ADVECT",
        section: "19.10.7",
        consumers: &[],
        trigger: "The advected film fails its mass gate after one repair cycle, or costs more than 15% of the step, or design rankings on the spill battery agree with static patches at a rank correlation of 0.95 or above",
        fallback: "Static film-friction patches under the law of §18; advection is not built",
        decided: "M6",
        mode: KillMode::Exit,
        reads: &["GATE-HAB-07"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-HARDCONTACT",
        section: "18.5",
        consumers: &[],
        trigger: "GATE-TRAC-09 fails after one repair cycle",
        fallback: "Fixed-iteration island solvers on `batch-cpu` with a residual flag; CL-H remains the referee's specification and a model-form arm under `strict`",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &["GATE-TRAC-09"],
        reread: &["M6"],
    },
    LedgerSeed {
        id: "KILL-MESHGPU",
        section: "18.3",
        consumers: &[],
        trigger: "Mesh traversal on a GPU breaks fixed launch shapes or adds more than 15% to the step",
        fallback: "GPUs see thin geometry as analytic primitives only; meshes stay on the CPU tiers",
        decided: "M3",
        mode: KillMode::PilotBeforeFunding,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-RESPONSE",
        section: "18.5",
        consumers: &[],
        trigger: "Mode guards reroute more than half the columns on battery states",
        fallback: "Full solves per query",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SOIL",
        section: "18.17",
        consumers: &[],
        trigger: "GATE-TRAC-08 fails after one repair cycle, or no soil card can be sourced with provenance",
        fallback: "A rigid floor with rolling resistance and a drag card labeled `assumed`; soft-ground results labeled exploratory",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-TRAC-08"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-BANK-BREADTH",
        section: "19.15",
        consumers: &[],
        trigger: "Held-out success does not rise with scene breadth beyond its confidence sequence",
        fallback: "The bank serves evaluation, qualification, replay, clearance and retrofit search and large scenes; training keeps per-card resident sets",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-DRESSING",
        section: "19.7",
        consumers: &[],
        trigger: "A dressing item breaks the fixed launch shape or the determinism class of a batch, adds more than 25% to step cost, or exposes no failure class beyond the proxies on the M5 battery",
        fallback: "Structural proxies and static clutter only",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &[],
        reread: &["M6"],
    },
    LedgerSeed {
        id: "KILL-FCLEAR",
        section: "19.11",
        consumers: &[],
        trigger: "One false witness or false cut survives a repair cycle, or more than 30% of doorway queries on the archetype battery stay `unresolved` after refinement",
        fallback: "The route-graph traversability check for a nominal footprint, labeled heuristic",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-HAB-10"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-INGEST",
        section: "19.13",
        consumers: &[],
        trigger: "GATE-HAB-03 cannot pass with a scale label of `witnessed` or better after one repair cycle",
        fallback: "The place is authored in the interior grammar from a tape-measure survey, and the pack says it is a proxy",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &["GATE-HAB-03"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-LIVING",
        section: "19.10",
        consumers: &[],
        trigger: "The proxies reproduce at least 90% of the full-model failures (GATE-HAB-09), or an island costs more than 181 rigid worlds at 5% activity with no route to less",
        fallback: "The Solid tier and the Frontier proxies are the product; coupled islands are not built; reports say deformable matter is represented by proxy",
        decided: "M6",
        mode: KillMode::PilotBeforeFunding,
        reads: &["GATE-HAB-09"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-POOL",
        section: "19.15",
        consumers: &[],
        trigger: "Measured deduplication on the archetype battery below 1.5",
        fallback: "Dense per-variant fields behind the same directory interface",
        decided: "M2",
        mode: KillMode::Exit,
        reads: &["GATE-HAB-13"],
        reread: &["M3"],
    },
    LedgerSeed {
        id: "KILL-PROXY",
        section: "19.10",
        consumers: &[],
        trigger: "The proxy pilot's falsifier fires (Solid proxies already reproduce the failures of the articulated ones), or the cost exceeds its target with no route to less",
        fallback: "Solid proxies in training batches; articulated proxies in evaluation batches only, or not at all",
        decided: "M6",
        mode: KillMode::PilotBeforeFunding,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-RETROFIT",
        section: "19.12",
        consumers: &[],
        trigger: "On the home battery kits flip fewer than 30% of the failures attributed to a building feature, or more than 10% of kit verdicts reverse on the referee",
        fallback: "The catalog remains the edit vocabulary of Nemesis; the search verb is withdrawn",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-HAB-11"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SLOSH",
        section: "19.10",
        consumers: &[],
        trigger: "The frequency gate fails after one repair cycle, or sprung masses change no ranking on the carried-container battery",
        fallback: "Rigid ballast, with a spill metric computed from payload acceleration",
        decided: "M6",
        mode: KillMode::Exit,
        reads: &["GATE-HAB-08"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-ALIAS",
        section: "20.21",
        consumers: &[],
        trigger: "One false witness from the searched lane",
        fallback: "Structural, enumerated and declared witnesses only",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-SENS-09"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-EXPOSURE",
        section: "20.21",
        consumers: &[],
        trigger: "Exposure integration costs more than 25% of the ray stage, or changes no mask statistic beyond noise",
        fallback: "Midpoint sampling",
        decided: "M2",
        mode: KillMode::Exit,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SCHED",
        section: "20.21",
        consumers: &[],
        trigger: "The race check misses a planted race",
        fallback: "The fixed total order, with no enumeration",
        decided: "M2",
        mode: KillMode::Exit,
        reads: &["PILOT-C-19"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-BUCKET",
        section: "21.11",
        consumers: &[],
        trigger: "More than eight buckets are needed to hold Ω₃ ≤ 2 on the reference family corpus, or the mixed batch of GATE-SPARK-10 runs below 0.5 of the harmonic mean of its homogeneous rates after one optimization pass",
        fallback: "At most nine padded per-family templates, each a homogeneous environment, scheduled in turn; parameter variants are unaffected",
        decided: "M2",
        mode: KillMode::Exit,
        reads: &["GATE-SPARK-10"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-D1",
        section: "21.15",
        consumers: &[],
        trigger: "GATE-SPARK-01 or GATE-SPARK-02 shows that a device family cannot hold bit equality with `batch-cpu` for the floating kernels of the step",
        fallback: "That family is class D2 for itself and D3 against others, with the decision-level test of §35.4; a teleported world is a tolerance replay; cross-family comparisons are unpaired; the replay claim of §6 and §29 is reworded",
        decided: "M2",
        mode: KillMode::Exit,
        reads: &["GATE-SPARK-01", "GATE-SPARK-02"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-FLEET",
        section: "21.17",
        consumers: &[],
        trigger: "The pilot shows g < 1/3, or after one repair cycle the paired lower bound of campaign speedup at GATE-SPARK-13 is below 1.3 against the better single machine",
        fallback: "The machines run standalone; jobs are assigned by the role table; the seeds-only rule stays",
        decided: "M4",
        mode: KillMode::PilotBeforeFunding,
        reads: &["GATE-SPARK-13"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-KIR",
        section: "21.6",
        consumers: &[],
        trigger: "At M2 the derivation toolchain cannot express or emit more than 20% of the kernel arithmetic, or emitted kernels miss BET-01's speed bound after one optimization pass",
        fallback: "Arithmetic is hand-written in Rust and the dialect and bound by differential tests; certificates fall back per KILL-LEMMA",
        decided: "M2",
        mode: KillMode::Exit,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-MEGA",
        section: "21.18",
        consumers: &[],
        trigger: "In the one-week fusion pilot (8,192 worlds, digests unchanged) the paired lower bound on the whole step is below 2.0",
        fallback: "The staged step plan, which is the design of record",
        decided: "M8",
        mode: KillMode::PilotBeforeFunding,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-METAL",
        section: "21.24",
        consumers: &[],
        trigger: "GATE-SPARK-04 fails after one optimization pass, or the Metal backend cannot hold run-to-run determinism",
        fallback: "Metal becomes a development and replay tier; CUDA is the training tier; the Mac trains on `batch-cpu`",
        decided: "M2",
        mode: KillMode::Exit,
        reads: &["GATE-SPARK-04"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SPECIALIZE",
        section: "21.18",
        consumers: &["17.9"],
        trigger: "In the pilot the specialized kernel is below 1.2 times the data-driven one on the whole step, or takes more than 60 s to compile; or the M2 profile shows a specializable share under one third",
        fallback: "Data-driven kernels only; derivation stays for correctness, certificates and the derivative kernels of CPU solvers",
        decided: "M4",
        mode: KillMode::PilotBeforeFunding,
        reads: &["GATE-SPARK-14"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-PARITY",
        section: "36.16",
        consumers: &[],
        trigger: "At M2 exit, after one profile-guided optimization pass, the paired lower bound of a physics row (1, 7 or 8 of §36.3) is below 0.33 of the incumbent on the same card",
        fallback: "Feature work on the device tier stops until the row is inside tolerance; the arithmetic of §2 and §39 is redone with measured rates before the partial gate, where shipping the layer is decided. Between 0.33 and 0.67: a recorded defect, one further pass, a disclosure on every Performance claim",
        decided: "M2",
        mode: KillMode::Exit,
        reads: &["GATE-SPARK-03", "GATE-SPARK-21"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SHARD",
        section: "36.6",
        consumers: &[],
        trigger: "After one optimization pass the paired lower bound of strong scaling at equal task quality is below 1.6",
        fallback: "No further sharding work is funded; the two cards run as independent job lanes; the tolerance of 1.25 still applies where synchronous sharding is used",
        decided: "M2",
        mode: KillMode::Exit,
        reads: &["GATE-SPARK-20"],
        reread: &[],
    },
];

/// The eight rows entered by `introduce` amendments (`N40-24` step 1b and review note S-07), in amendment order.
pub const INTRODUCED: &[LedgerSeed] = &[
    LedgerSeed {
        id: "KILL-HULL",
        section: "18.3",
        consumers: &[],
        trigger: "The convex-hull pilot's falsifier holds, or the hull parity lane of the mechanism fails after one repair cycle",
        fallback: "Primitive unions with their recorded fitting error",
        decided: "M6",
        mode: KillMode::PilotBeforeFunding,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-STRIBECK",
        section: "18.6",
        consumers: &[],
        trigger: "A falsifier of the Stribeck pilot holds (at h = 2 ms the stick-slip amplitude or period differs from the referee by more than 10%; halving h changes the amplitude by more than 5%; fewer than 5% of episode outcomes change against both constant-coefficient arms)",
        fallback: "Constant dry coefficients; the lagged law on transactional profiles only, if only the step-size falsifier fired",
        decided: "M6",
        mode: KillMode::PilotBeforeFunding,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-TYRE",
        section: "18.17",
        consumers: &["18.9"],
        trigger: "The tyre-law pilot's falsifier holds (rankings unchanged against a rigid wheel on the vehicle corpus: no pair of the at least 12 designs swaps order with a paired difference resolved at the 5% level under both arms, 64 worlds per design per arm), or the tyre rows of GATE-TRAC-08 fail after one repair cycle",
        fallback: "Rigid wheels with the friction cone and a rolling-resistance row",
        decided: "M4",
        mode: KillMode::PilotBeforeFunding,
        reads: &["GATE-TRAC-08"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-GRANULAR",
        section: "18.17",
        consumers: &["18.10"],
        trigger: "The granular-media pilot's falsifier holds (error above 20% against the published curve at any of the at least five compared depths on either fixture), or the mechanism's force rows fail after one repair cycle",
        fallback: "The soft-soil law with a card labelled `assumed`",
        decided: "M6",
        mode: KillMode::PilotBeforeFunding,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SEGMENT",
        section: "29.11",
        consumers: &[],
        trigger: "The segment-mode pilot's falsifier holds (AUC lower bound at or below 0.5 in both reference classes)",
        fallback: "No segment mode; whole-episode promotion only",
        decided: "M3",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-KIN-01"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-RUNTIMECLOSURE",
        section: "14.10",
        consumers: &["16.12"],
        trigger: "Clause (a) or (c) of the runtime-closure pilot's falsifier holds: under `strict`, a capture velocity or energy loss of fixture A off by more than 10⁻⁹ relative, or an energy-ledger residual across an attachment above the transaction's tolerance; or a world's digest changed by a co-tenant's attachment",
        fallback: "No run-time loops: a dual-arm variant carries its payload welded to both tools at compile time, with no grasp transition",
        decided: "M6",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-KIN-05"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-CONTINUUM",
        section: "14.10",
        consumers: &["C.1.4"],
        trigger: "The continuum-arm pilot's falsifier holds (item 5 of its protocol)",
        fallback: "The labelled serial-chain proxy stays the only form of the variant",
        decided: "M8",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-KIN-06"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-CLOSUREROW",
        section: "16.12",
        consumers: &[],
        trigger: "The compliant-closure pilot's falsifier holds (no stiffness of the sweep achieves, on both four-bar mechanisms at h = 2 ms in `f32` within the default iteration budget, both a maximum loop residual below 10⁻⁴ m and an RMS crank-torque error below 2% of the reference)",
        fallback: "Loops on lockstep tiers are admitted only through closed-form elimination where it applies; other loops are refused on lockstep tiers and routed to `strict`",
        decided: "M2",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-KIN-04"],
        reread: &[],
    },
];

/// The rows decided per scope (`N40-24` step 1a): no other row of the group carries a `scope_kind`.
pub const SCOPE_KINDS: &[(&str, ScopeKind)] = &[
    ("KILL-SHADOW", ScopeKind::Backend),
    (KILL_HARDCONTACT, ScopeKind::Backend),
    (KILL_RESPONSE, ScopeKind::Family),
    (KILL_DRESSING, ScopeKind::Item),
    ("KILL-LIVING", ScopeKind::Kind),
    (KILL_PROXY, ScopeKind::Mechanism),
    (KILL_D1, ScopeKind::Backend),
];

/// The `scope_kind` a row of the group carries, if any.
#[must_use]
pub fn scope_kind(id: &str) -> Option<ScopeKind> {
    SCOPE_KINDS.iter().find(|(i, _)| *i == id).map(|(_, k)| *k)
}

/// A ratio `num / den` of two non-negative measured quantities (a paired lower bound, a gain, a share).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ratio {
    pub num: u64,
    pub den: u64,
}

impl Ratio {
    #[must_use]
    pub const fn new(num: u64, den: u64) -> Self {
        Self { num, den }
    }

    /// `self < p / q`, exactly.
    #[must_use]
    pub const fn below(self, p: u64, q: u64) -> bool {
        (self.num as u128) * (q as u128) < (p as u128) * (self.den as u128)
    }

    /// `self > p / q`, exactly.
    #[must_use]
    pub const fn above(self, p: u64, q: u64) -> bool {
        (self.num as u128) * (q as u128) > (p as u128) * (self.den as u128)
    }
}

/// The three bands of KILL-PARITY on the paired lower bound of a physics row against the incumbent on one card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParityBand {
    /// Below 0.33: the kill fires; feature work on the device tier stops.
    Fires,
    /// From 0.33 to below 0.67: a recorded defect, one further pass, a disclosure on every Performance claim.
    RecordedDefect,
    /// At or above 0.67: inside tolerance.
    InsideTolerance,
}

/// KILL-PARITY's band for a paired lower bound.
#[must_use]
pub const fn parity_band(lower_bound: Ratio) -> ParityBand {
    if lower_bound.below(33, 100) {
        ParityBand::Fires
    } else if lower_bound.below(67, 100) {
        ParityBand::RecordedDefect
    } else {
        ParityBand::InsideTolerance
    }
}

/// KILL-SHARD: after one optimization pass the paired lower bound of strong scaling is below 1.6.
#[must_use]
pub const fn kill_shard_fired(strong_scaling_lb: Ratio) -> bool {
    strong_scaling_lb.below(16, 10)
}

/// GATE-SPARK-20's strong-scaling tolerance, 1.25 (a gate's tolerance, not the kill threshold).
#[must_use]
pub const fn gate_spark_20_strong_met(strong_scaling_lb: Ratio) -> bool {
    !strong_scaling_lb.below(125, 100)
}

/// The mixed-batch kill threshold of KILL-PHYLUM and KILL-BUCKET: below 0.5 of the harmonic mean of the homogeneous
/// rates, or more than eight buckets.
#[must_use]
pub const fn mixed_batch_kill(of_harmonic_mean: Ratio, buckets: u32) -> bool {
    of_harmonic_mean.below(1, 2) || buckets > 8
}

/// The gates' mixed-batch tolerance, 0.70 of the harmonic mean (GATE-PHYLUM-03, GATE-SPARK-10).
#[must_use]
pub const fn mixed_batch_tolerance_met(of_harmonic_mean: Ratio) -> bool {
    !of_harmonic_mean.below(70, 100)
}

/// KILL-TREEOP: whole-step gain below 1.15 at 64 degrees of freedom on the M2 profile.
#[must_use]
pub const fn kill_treeop_fired(whole_step_gain: Ratio) -> bool {
    whole_step_gain.below(115, 100)
}

/// KILL-FAMILYLANE: measured whole-step gain below 1.15 on the mixed workload, or overhead h ≥ f·(1 − 1/r)
/// (f, r and h as ratios: the accelerated share, the stage speedup and the overhead share).
#[must_use]
pub fn kill_familylane_fired(whole_step_gain: Ratio, f: Ratio, r: Ratio, h: Ratio) -> bool {
    // h ≥ f·(1 − 1/r) ⇔ h.num·f.den·r.num ≥ f.num·(r.num − r.den)·h.den, for r ≥ 1.
    let overhead_eats_gain = r.num <= r.den
        || (h.num as u128) * (f.den as u128) * (r.num as u128)
            >= (f.num as u128) * ((r.num - r.den) as u128) * (h.den as u128);
    whole_step_gain.below(115, 100) || overhead_eats_gain
}

/// KILL-QUOTIENT: one false quotient survives a repair cycle, or digest classes save less than 5% of dispatches.
#[must_use]
pub const fn kill_quotient_fired(
    false_quotients_after_repair: u64,
    dispatch_saving: Ratio,
) -> bool {
    false_quotients_after_repair >= 1 || dispatch_saving.below(5, 100)
}

/// KILL-FILM: the film law changes fewer than 10% of episode outcomes against a constant-coefficient patch, or adds
/// more than 5% to step time.
#[must_use]
pub const fn kill_film_fired(outcomes_changed: Ratio, step_time_added: Ratio) -> bool {
    outcomes_changed.below(10, 100) || step_time_added.above(5, 100)
}

/// KILL-ADVECT: the mass gate fails after one repair cycle, or the advected film costs more than 15% of the step, or
/// rankings agree with static patches at a rank correlation of 0.95 or above.
#[must_use]
pub const fn kill_advect_fired(
    mass_gate_failed: bool,
    step_share: Ratio,
    rank_correlation: Ratio,
) -> bool {
    mass_gate_failed || step_share.above(15, 100) || !rank_correlation.below(95, 100)
}

/// KILL-LIVING: the proxies reproduce at least 90% of the full-model failures, or an island costs more than 181
/// rigid worlds at 5% activity with no route to less.
#[must_use]
pub const fn kill_living_fired(
    proxy_reproduced: Ratio,
    island_cost_in_rigid_worlds: u64,
    route_to_less: bool,
) -> bool {
    !proxy_reproduced.below(90, 100) || (island_cost_in_rigid_worlds > 181 && !route_to_less)
}

/// KILL-POOL: measured deduplication on the archetype battery below 1.5.
#[must_use]
pub const fn kill_pool_fired(deduplication: Ratio) -> bool {
    deduplication.below(15, 10)
}

/// KILL-RETROFIT: kits flip fewer than 30% of the failures attributed to a building feature, or more than 10% of kit
/// verdicts reverse on the referee.
#[must_use]
pub const fn kill_retrofit_fired(flipped: Ratio, reversed: Ratio) -> bool {
    flipped.below(30, 100) || reversed.above(10, 100)
}

/// KILL-KIR: the derivation toolchain cannot express or emit more than 20% of the kernel arithmetic, or emitted
/// kernels miss BET-01's speed bound after one optimization pass.
#[must_use]
pub const fn kill_kir_fired(not_expressible: Ratio, speed_bound_missed: bool) -> bool {
    not_expressible.above(20, 100) || speed_bound_missed
}

/// KILL-MEGA: in the fusion pilot the paired lower bound on the whole step is below 2.0.
#[must_use]
pub const fn kill_mega_fired(whole_step_lb: Ratio) -> bool {
    whole_step_lb.below(2, 1)
}

/// KILL-SPECIALIZE: the specialized kernel below 1.2 times the data-driven one on the whole step, or more than 60 s
/// to compile; or a specializable share under one third in the M2 profile.
#[must_use]
pub const fn kill_specialize_fired(
    speedup: Ratio,
    compile_s: u64,
    specializable_share: Ratio,
) -> bool {
    speedup.below(12, 10) || compile_s > 60 || specializable_share.below(1, 3)
}

/// KILL-FLEET: the pilot shows g < 1/3, or the paired lower bound of campaign speedup at GATE-SPARK-13 is below 1.3
/// against the better single machine after one repair cycle.
#[must_use]
pub const fn kill_fleet_fired(g: Ratio, campaign_speedup_lb: Ratio) -> bool {
    g.below(1, 3) || campaign_speedup_lb.below(13, 10)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::gates_v0::GateRegistry;
    use crate::register::kill::{
        KillDueContext, KillOutcome, SeededKillRow, decisions_in_force, due_kill_gates,
        effective_fallback_text, format_introduce_inline_table,
    };
    use crate::register::ledger::seeded_kill_rows;
    use crate::register::validate::{Register, ValidationContext, parse_and_validate_bytes};

    const RHEX: &str = "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd";

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn gates_text() -> String {
        fs::read_to_string(repo_root().join("registries/gates.toml"))
            .expect("read registries/gates.toml")
    }

    fn load(text: &str, ctx: &ValidationContext) -> Result<Register, Vec<String>> {
        parse_and_validate_bytes(text.as_bytes(), "planted.toml", ctx).map_err(|v| {
            v.iter()
                .map(|x| format!("{} {:?} {}", x.reason, x.gate_id, x.message))
                .collect()
        })
    }

    fn committed() -> Register {
        match load(&gates_text(), &ValidationContext::default()) {
            Ok(r) => r,
            Err(v) => panic!("registries/gates.toml does not load: {v:?}"),
        }
    }

    fn seeded_ids() -> BTreeSet<&'static str> {
        SEEDS.iter().map(|s| s.id).collect()
    }

    fn introduced_ids() -> BTreeSet<&'static str> {
        INTRODUCED.iter().map(|s| s.id).collect()
    }

    fn seed(id: &str) -> &'static LedgerSeed {
        SEEDS.iter().find(|s| s.id == id).expect("seeded row")
    }

    /// Replay base: this group's seeds, and every other kill row of `reg` (other groups) at its current text,
    /// except the identifiers in `unseeded`, which must enter by amendment.
    fn replay_seeds(reg: &Register, unseeded: &[&str]) -> BTreeMap<String, SeededKillRow> {
        let mut seeds = seeded_kill_rows(SEEDS);
        for g in reg.gates.iter().filter(|g| g.is_kill()) {
            if unseeded.contains(&g.id.as_str()) || seeded_ids().contains(g.id.as_str()) {
                continue;
            }
            seeds.insert(
                g.id.clone(),
                SeededKillRow {
                    trigger: g.kill.trigger.clone().unwrap_or_default(),
                    fallback: g.kill.fallback.clone().unwrap_or_default(),
                    decided: g.kill.decided.clone(),
                    mode: g.kill.mode,
                    reads: g.kill.reads.clone(),
                },
            );
        }
        seeds
    }

    fn seeded_ctx(reg: &Register, unseeded: &[&str]) -> ValidationContext {
        let mut ctx = ValidationContext::default();
        ctx.kill.seeded_kill_rows = Some(replay_seeds(reg, unseeded));
        ctx
    }

    fn reasons_for(text: &str, ctx: &ValidationContext, id: &str) -> Vec<String> {
        match parse_and_validate_bytes(text.as_bytes(), "planted.toml", ctx) {
            Ok(_) => Vec::new(),
            Err(v) => v
                .iter()
                .filter(|x| x.gate_id.as_deref() == Some(id))
                .map(|x| x.reason.to_string())
                .collect(),
        }
    }

    fn entry(
        id: &str,
        exit: &str,
        scope: Option<&str>,
        outcome: &str,
        form: Option<&str>,
    ) -> String {
        let scope = scope
            .map(|s| format!("scope = \"{s}\", "))
            .unwrap_or_default();
        let form = form
            .map(|f| format!(", fallback_form = \"{f}\""))
            .unwrap_or_default();
        format!(
            "{{ exit = \"{exit}\", {scope}outcome = \"{outcome}\", adr = \"docs/adr/ADR-{id}-{exit}.md\", date = \"2027-02-01\", session = \"s-decide\", receipts = [\"{RHEX}\"]{form} }}"
        )
    }

    fn with_decisions(text: &str, id: &str, entries: &[String]) -> String {
        let at = text.find(&format!("id = \"{id}\"\n")).expect("row present");
        let end = text[at..].find("\n\n").map_or(text.len(), |e| at + e + 1);
        format!(
            "{}decision = [\n  {}\n]\n{}",
            &text[..end],
            entries.join(",\n  "),
            &text[end..]
        )
    }

    fn without_amendment(text: &str, gate: &str) -> String {
        let marker = "\n[[amendment]]\n";
        let mut starts: Vec<usize> = text.match_indices(marker).map(|(i, _)| i + 1).collect();
        starts.push(text.len());
        for w in starts.windows(2) {
            let block = &text[w[0]..w[1]];
            if block.contains(&format!("gate = \"{gate}\"\n"))
                && block.contains("field = \"introduce\"\n")
            {
                return format!("{}{}", &text[..w[0]], &text[w[1]..]);
            }
        }
        panic!("no introduce amendment for {gate}");
    }

    fn due_exits(reg: &Register, id: &str) -> Vec<usize> {
        (0..=8)
            .filter(|m| {
                due_kill_gates(reg, &format!("M{m}"), &KillDueContext::default())
                    .iter()
                    .any(|i| i.gate_id == id)
            })
            .collect()
    }

    #[test]
    fn thirty_five_rows() {
        assert_eq!(SEEDS.len(), 35);
        assert_eq!(seeded_ids().len(), 35, "seed identifiers are unique");
        assert!(seeded_ids().is_disjoint(&introduced_ids()));
        let reg = committed();
        for s in SEEDS.iter().chain(INTRODUCED) {
            let rows: Vec<_> = reg.gates.iter().filter(|g| g.id == s.id).collect();
            assert_eq!(rows.len(), 1, "{} must be one row of the register", s.id);
            assert!(
                rows[0].is_kill() && rows[0].kill.mode_explicit,
                "{} is a kill record with its mode",
                s.id
            );
            assert!(rows[0].kill.decisions.is_empty(), "{} is undecided", s.id);
        }
        // AC4: the rows whose trigger is a pilot are pilot-before-funding; every other seeded row `exit`.
        let pilots = [
            "KILL-FDGRAD",
            "KILL-MESHGPU",
            "KILL-LIVING",
            "KILL-MEGA",
            "KILL-FAMILYLANE",
            "KILL-SPECIALIZE",
            "KILL-FLEET",
            KILL_PROXY,
        ];
        for s in SEEDS {
            let want = if pilots.contains(&s.id) {
                KillMode::PilotBeforeFunding
            } else {
                KillMode::Exit
            };
            assert_eq!(reg.get(s.id).expect("row").kill.mode, want, "{} mode", s.id);
        }
        // AC3: the consumers.
        assert_eq!(reg.get("KILL-FDGRAD").expect("row").consumers, ["28.8"]);
        assert_eq!(reg.get("KILL-SPECIALIZE").expect("row").consumers, ["17.9"]);
    }

    #[test]
    fn text_equals_seed() {
        let reg = committed();
        for s in SEEDS.iter().chain(INTRODUCED) {
            let g = reg.get(s.id).expect("row present");
            assert_eq!(
                g.kill.trigger.as_deref(),
                Some(s.trigger),
                "{} trigger",
                s.id
            );
            assert_eq!(
                g.kill.fallback.as_deref(),
                Some(s.fallback),
                "{} fallback",
                s.id
            );
            assert_eq!(
                g.kill.decided.as_deref(),
                Some(s.decided),
                "{} decided",
                s.id
            );
            assert_eq!(g.kill.mode, s.mode, "{} mode", s.id);
            assert_eq!(g.kill.reads, s.reads, "{} reads", s.id);
            assert_eq!(g.kill.reread, s.reread, "{} reread", s.id);
            assert_eq!(g.section, s.section, "{} owner section", s.id);
            assert_eq!(g.consumers, s.consumers, "{} consumers", s.id);
        }
        let list = fs::read_to_string(repo_root().join(IDS_PATH)).expect("read the ids list");
        let listed: Vec<(String, String)> = list
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .map(|l| {
                let mut it = l.split_whitespace();
                (
                    it.next().unwrap_or("").to_owned(),
                    it.next().unwrap_or("").to_owned(),
                )
            })
            .collect();
        let want: Vec<(String, String)> = SEEDS
            .iter()
            .chain(INTRODUCED)
            .map(|s| (s.id.to_owned(), s.seed_hash()))
            .collect();
        assert_eq!(
            listed, want,
            "{IDS_PATH} must list every row with kill_row_seed_hash"
        );
        // Replay: the seeded rows from SEEDS, the introduced rows from their `introduce` amendments.
        let introduced: Vec<&str> = INTRODUCED.iter().map(|s| s.id).collect();
        let ctx = seeded_ctx(&reg, &introduced);
        let text = gates_text();
        if let Err(v) = parse_and_validate_bytes(text.as_bytes(), "registries/gates.toml", &ctx) {
            let ours: Vec<_> = v
                .iter()
                .filter(|x| {
                    x.gate_id
                        .as_deref()
                        .is_some_and(|i| seeded_ids().contains(i) || introduced_ids().contains(i))
                })
                .collect();
            assert!(
                ours.is_empty(),
                "replay from the seeds must be clean: {ours:?}"
            );
        }
        // RC-11: one changed character of a seeded fallback, with no amendment, is caught naming row and field.
        let anchor = "the seeds-only rule stays";
        assert_eq!(text.matches(anchor).count(), 1);
        let edited = text.replacen(anchor, "the seeds-only rule stay", 1);
        let errs = parse_and_validate_bytes(edited.as_bytes(), "rc11.toml", &ctx)
            .expect_err("edit caught");
        assert!(
            errs.iter()
                .any(|v| v.gate_id.as_deref() == Some("KILL-FLEET")
                    && v.field.as_deref() == Some("fallback")),
            "a hand edit of KILL-FLEET's fallback must name the row and field: {errs:?}"
        );
    }

    #[test]
    fn decided_by_exit() {
        let mut by_decided = [0usize; 9];
        for s in SEEDS {
            by_decided[s.decided[1..].parse::<usize>().expect("milestone")] += 1;
        }
        assert_eq!(by_decided, [0, 0, 11, 7, 7, 5, 4, 0, 1]);
        // The due sets add the re-readings: KILL-POOL at M3, KILL-HARDCONTACT and KILL-DRESSING at M6.
        let reg = committed();
        let counts: Vec<usize> = (0..=8)
            .map(|m| {
                due_kill_gates(&reg, &format!("M{m}"), &KillDueContext::default())
                    .iter()
                    .filter(|i| seeded_ids().contains(i.gate_id.as_str()))
                    .count()
            })
            .collect();
        assert_eq!(counts, vec![0, 0, 11, 8, 7, 5, 6, 0, 1]);
    }

    /// AC2 and RC-39: Traction's film law and Habitat's advected film are two rows, and Habitat's trigger entered
    /// under the name KILL-FILM is caught.
    #[test]
    fn film_and_advect_are_two() {
        let reg = committed();
        let (film, advect) = (
            reg.get(KILL_FILM).expect("row"),
            reg.get(KILL_ADVECT).expect("row"),
        );
        assert_eq!(
            (film.section.as_str(), advect.section.as_str()),
            ("18.8", "19.10.7")
        );
        assert_ne!(film.kill.trigger, advect.kill.trigger);
        assert_ne!(film.kill.fallback, advect.kill.fallback);
        let text = gates_text();
        let film_trigger = format!("trigger = \"{}\"", seed(KILL_FILM).trigger);
        assert_eq!(text.matches(&film_trigger).count(), 1);
        let planted = text.replacen(
            &film_trigger,
            &format!("trigger = \"{}\"", seed(KILL_ADVECT).trigger),
            1,
        );
        let ctx = seeded_ctx(&reg, &[]);
        assert!(
            reasons_for(&planted, &ctx, KILL_FILM)
                .iter()
                .any(|r| r == "changed-without-amendment"),
            "the advected-film trigger under the name KILL-FILM must be refused"
        );
        assert!(kill_film_fired(Ratio::new(9, 100), Ratio::new(0, 100)));
        assert!(kill_film_fired(Ratio::new(50, 100), Ratio::new(6, 100)));
        assert!(!kill_film_fired(Ratio::new(10, 100), Ratio::new(5, 100)));
        assert!(kill_advect_fired(
            false,
            Ratio::new(16, 100),
            Ratio::new(0, 1)
        ));
        assert!(kill_advect_fired(
            false,
            Ratio::new(0, 100),
            Ratio::new(95, 100)
        ));
        assert!(!kill_advect_fired(
            false,
            Ratio::new(15, 100),
            Ratio::new(94, 100)
        ));
        assert!(kill_advect_fired(
            true,
            Ratio::new(0, 100),
            Ratio::new(0, 100)
        ));
    }

    #[test]
    fn parity_bands() {
        assert_eq!(parity_band(Ratio::new(30, 100)), ParityBand::Fires);
        assert_eq!(parity_band(Ratio::new(50, 100)), ParityBand::RecordedDefect);
        assert_eq!(
            parity_band(Ratio::new(70, 100)),
            ParityBand::InsideTolerance
        );
        assert_eq!(
            parity_band(Ratio::new(33, 100)),
            ParityBand::RecordedDefect,
            "0.33 is not below 0.33"
        );
        assert_eq!(
            parity_band(Ratio::new(67, 100)),
            ParityBand::InsideTolerance,
            "0.67 is inside"
        );
        let t = seed("KILL-PARITY");
        assert!(t.trigger.contains("below 0.33") && t.fallback.contains("Between 0.33 and 0.67"));
    }

    #[test]
    fn bucket_and_phylum_share_fallback() {
        for id in [KILL_PHYLUM, KILL_BUCKET] {
            let f = seed(id).fallback;
            assert!(
                f.to_lowercase().contains("per-family templates"),
                "{id} falls back to per-family templates: {f}"
            );
            assert!(
                seed(id).trigger.contains("0.5") && seed(id).trigger.contains("eight buckets"),
                "{id}"
            );
        }
        // The kill threshold 0.5 against the gates' tolerance 0.70: in between, the gate fails and the kill holds.
        assert!(
            !mixed_batch_tolerance_met(Ratio::new(60, 100))
                && !mixed_batch_kill(Ratio::new(60, 100), 8)
        );
        assert!(
            mixed_batch_kill(Ratio::new(49, 100), 8) && mixed_batch_kill(Ratio::new(90, 100), 9)
        );
        assert!(mixed_batch_tolerance_met(Ratio::new(70, 100)));
    }

    #[test]
    fn shard_threshold() {
        let lb = Ratio::new(15, 10);
        assert!(
            kill_shard_fired(lb) && gate_spark_20_strong_met(lb),
            "1.5 fires the kill while 1.25 is met"
        );
        assert!(!kill_shard_fired(Ratio::new(16, 10)));
        assert!(!gate_spark_20_strong_met(Ratio::new(124, 100)));
        assert!(seed("KILL-SHARD").trigger.contains("below 1.6"));
        assert!(seed("KILL-SHARD").fallback.contains("1.25"));
    }

    #[test]
    fn scoped_rows() {
        let reg = committed();
        for s in SEEDS.iter().chain(INTRODUCED) {
            assert_eq!(
                reg.get(s.id).expect("row").kill.scope_kind,
                scope_kind(s.id),
                "{} scope_kind",
                s.id
            );
        }
        assert_eq!(
            SEEDS.iter().filter(|s| scope_kind(s.id).is_some()).count(),
            7
        );
        let text = gates_text();
        let ctx = ValidationContext::default();
        // KILL-D1: one entry per device family and no whole-row entry.
        let d1 = [
            entry(KILL_D1, "M2", Some("backend:gpu-cuda"), "fired", None),
            entry(KILL_D1, "M2", Some("backend:gpu-metal"), "not-fired", None),
        ];
        let r = load(&with_decisions(&text, KILL_D1, &d1), &ctx).expect("per-family entries load");
        let force = decisions_in_force(r.get(KILL_D1).expect("row"), &r);
        assert_eq!(force.len(), 2);
        assert!(!force.contains_key(&None), "no whole-row entry");
        // KILL-RESPONSE: three family entries.
        let resp: Vec<String> = ["counterfactual", "adjoint", "stencil"]
            .iter()
            .map(|f| {
                entry(
                    KILL_RESPONSE,
                    "M4",
                    Some(&format!("family:{f}")),
                    "not-fired",
                    None,
                )
            })
            .collect();
        assert!(load(&with_decisions(&text, KILL_RESPONSE, &resp), &ctx).is_ok());
        // KILL-PROXY: a fired mechanism entry with one of the row's two forms; without a form it reads "not at all".
        let form = "articulated proxies in evaluation batches only";
        let proxy = [
            entry(
                KILL_PROXY,
                "M6",
                Some("mechanism:hinged-rug"),
                "fired",
                Some(form),
            ),
            entry(
                KILL_PROXY,
                "M6",
                Some("mechanism:chain-cord"),
                "fired",
                None,
            ),
        ];
        let r =
            load(&with_decisions(&text, KILL_PROXY, &proxy), &ctx).expect("mechanism entries load");
        let row = r.get(KILL_PROXY).expect("row");
        let force = decisions_in_force(row, &r);
        assert_eq!(
            effective_fallback_text(row, force[&Some("mechanism:hinged-rug".to_owned())]),
            form
        );
        assert_eq!(
            effective_fallback_text(row, force[&Some("mechanism:chain-cord".to_owned())]),
            "not at all"
        );
        // Scopes the rows do not carry are refused.
        for (id, scope) in [
            (KILL_FILM, "backend:gpu-metal"),
            (KILL_PROXY, "family:adjoint"),
        ] {
            let e = entry(id, seed(id).decided, Some(scope), "not-fired", None);
            let errs = load(&with_decisions(&text, id, &[e]), &ctx).expect_err("scope refused");
            assert!(
                errs.iter().any(|x| x.starts_with("decision-scope-invalid")),
                "{id} {scope}: {errs:?}"
            );
        }
        // KILL-FILM takes one whole entry.
        let film = [entry(KILL_FILM, "M3", None, "not-fired", None)];
        assert!(load(&with_decisions(&text, KILL_FILM, &film), &ctx).is_ok());
    }

    #[test]
    fn reread_rows() {
        let reg = committed();
        assert_eq!(due_exits(&reg, KILL_POOL), [2, 3]);
        assert_eq!(due_exits(&reg, KILL_HARDCONTACT), [5, 6]);
        assert_eq!(due_exits(&reg, KILL_DRESSING), [5, 6]);
        for s in SEEDS.iter().filter(|s| s.reread.is_empty()) {
            assert_eq!(due_exits(&reg, s.id).len(), 1, "{} is due once", s.id);
        }
        // An M6 entry for the actors leaves the M5 entry for the assets in force.
        let text = gates_text();
        let dressing = [
            entry(KILL_DRESSING, "M5", Some("item:assets"), "not-fired", None),
            entry(KILL_DRESSING, "M6", Some("item:actors"), "fired", None),
        ];
        let r = load(
            &with_decisions(&text, KILL_DRESSING, &dressing),
            &ValidationContext::default(),
        )
        .expect("dressing entries load");
        let force = decisions_in_force(r.get(KILL_DRESSING).expect("row"), &r);
        assert_eq!(
            force[&Some("item:assets".to_owned())].outcome,
            KillOutcome::NotFired
        );
        assert_eq!(
            force[&Some("item:actors".to_owned())].outcome,
            KillOutcome::Fired
        );
    }

    /// AC7: the eight rows load from their `introduce` amendments; each without it is refused; each names its pilot
    /// record where the identifier is assigned; a pilot naming one is no longer `to-register`.
    #[test]
    fn introduced_rows() {
        let reg = committed();
        assert_eq!(
            SEEDS.len(),
            35,
            "the introduced rows leave the seeded count at thirty-five"
        );
        let decided: Vec<(&str, &str)> = INTRODUCED.iter().map(|s| (s.id, s.decided)).collect();
        assert_eq!(
            decided,
            [
                ("KILL-HULL", "M6"),
                ("KILL-STRIBECK", "M6"),
                ("KILL-TYRE", "M4"),
                ("KILL-GRANULAR", "M6"),
                ("KILL-SEGMENT", "M3"),
                ("KILL-RUNTIMECLOSURE", "M6"),
                ("KILL-CONTINUUM", "M8"),
                ("KILL-CLOSUREROW", "M2"),
            ]
        );
        for (id, pilot) in [
            ("KILL-SEGMENT", "PILOT-KIN-01"),
            ("KILL-RUNTIMECLOSURE", "PILOT-KIN-05"),
            ("KILL-CONTINUUM", "PILOT-KIN-06"),
            ("KILL-CLOSUREROW", "PILOT-KIN-04"),
        ] {
            assert_eq!(reg.get(id).expect("row").kill.reads, [pilot], "{id}");
        }
        assert!(
            reg.get("KILL-TYRE")
                .expect("row")
                .kill
                .reads
                .iter()
                .any(|r| r == "GATE-TRAC-08")
        );
        let text = gates_text();
        for s in INTRODUCED {
            let g = reg.get(s.id).expect("row");
            assert_eq!(g.kill.mode, KillMode::PilotBeforeFunding, "{}", s.id);
            let amds: Vec<_> = reg.amendments.iter().filter(|a| a.gate == s.id).collect();
            assert_eq!(amds.len(), 1, "{} has one amendment", s.id);
            assert_eq!(
                (amds[0].field.as_str(), amds[0].old.as_str()),
                ("introduce", "")
            );
            assert_eq!(
                amds[0].new,
                format_introduce_inline_table(&s.seeded_kill_row())
            );
            let ctx = seeded_ctx(&reg, &[s.id]);
            assert!(
                reasons_for(&text, &ctx, s.id).is_empty(),
                "{} loads from its amendment",
                s.id
            );
            assert!(
                reasons_for(&without_amendment(&text, s.id), &ctx, s.id)
                    .iter()
                    .any(|r| r == "changed-without-amendment"),
                "{} with no amendment must be refused",
                s.id
            );
        }
        let gates = GateRegistry::load(&repo_root()).expect("load the register");
        for s in INTRODUCED {
            assert!(
                gates.is_kill_gate(s.id) && gates.get(s.id).is_none(),
                "{} is a registered kill gate",
                s.id
            );
        }
    }

    /// RC-10: KILL-CONTACT's trigger narrowed by an amendment dated after GATE-FID-01's first receipt is refused.
    #[test]
    fn trigger_lowered_after_receipt() {
        let text = gates_text();
        let reg = committed();
        let old = seed(KILL_CONTACT).trigger;
        let lowered = old.replacen("on slip or creep", "on slip", 1);
        assert_ne!(lowered, old);
        let live = format!("trigger = \"{old}\"");
        assert_eq!(text.matches(&live).count(), 1);
        let planted = |date: &str| {
            format!(
                "{}\n[[amendment]]\nid = \"AMD-9024\"\ngate = \"{KILL_CONTACT}\"\nfield = \"trigger\"\nold = \"{old}\"\nnew = \"{lowered}\"\nreason = \"creep clause dropped\"\ndate = \"{date}\"\ncommit = \"2424242424242424242424242424242424242424\"\n",
                text.replacen(&live, &format!("trigger = \"{lowered}\""), 1)
            )
        };
        let mut ctx = seeded_ctx(&reg, &[]);
        ctx.kill
            .gate_earliest_receipt_ts
            .insert("GATE-FID-01".to_owned(), "2027-06-01T12:00:00Z".to_owned());
        let late = reasons_for(&planted("2027-06-01T13:00:00Z"), &ctx, KILL_CONTACT);
        assert!(
            late.iter().any(|r| r == "amended-after-measurement"),
            "{late:?}"
        );
        assert!(reasons_for(&planted("2027-06-01T11:00:00Z"), &ctx, KILL_CONTACT).is_empty());
    }

    /// The known answers: each threshold on both sides, and stated by the seeded text.
    #[test]
    fn thresholds_known_answers() {
        assert!(
            kill_treeop_fired(Ratio::new(114, 100)) && !kill_treeop_fired(Ratio::new(115, 100))
        );
        let (f, r) = (Ratio::new(1, 2), Ratio::new(2, 1));
        assert!(!kill_familylane_fired(
            Ratio::new(12, 10),
            f,
            r,
            Ratio::new(24, 100)
        ));
        assert!(
            kill_familylane_fired(Ratio::new(12, 10), f, r, Ratio::new(25, 100)),
            "h = f·(1 − 1/r) = 0.25"
        );
        assert!(kill_familylane_fired(
            Ratio::new(114, 100),
            f,
            r,
            Ratio::new(0, 1)
        ));
        assert!(
            kill_quotient_fired(0, Ratio::new(4, 100))
                && !kill_quotient_fired(0, Ratio::new(5, 100))
        );
        assert!(kill_quotient_fired(1, Ratio::new(50, 100)));
        assert!(
            kill_living_fired(Ratio::new(90, 100), 0, true)
                && !kill_living_fired(Ratio::new(89, 100), 181, false)
        );
        assert!(
            kill_living_fired(Ratio::new(0, 100), 182, false)
                && !kill_living_fired(Ratio::new(0, 100), 182, true)
        );
        assert!(kill_pool_fired(Ratio::new(149, 100)) && !kill_pool_fired(Ratio::new(15, 10)));
        assert!(kill_retrofit_fired(Ratio::new(29, 100), Ratio::new(0, 1)));
        assert!(kill_retrofit_fired(
            Ratio::new(50, 100),
            Ratio::new(11, 100)
        ));
        assert!(!kill_retrofit_fired(
            Ratio::new(30, 100),
            Ratio::new(10, 100)
        ));
        assert!(
            kill_kir_fired(Ratio::new(21, 100), false)
                && !kill_kir_fired(Ratio::new(20, 100), false)
        );
        assert!(kill_mega_fired(Ratio::new(199, 100)) && !kill_mega_fired(Ratio::new(2, 1)));
        assert!(kill_specialize_fired(
            Ratio::new(119, 100),
            10,
            Ratio::new(1, 2)
        ));
        assert!(kill_specialize_fired(
            Ratio::new(2, 1),
            61,
            Ratio::new(1, 2)
        ));
        assert!(kill_specialize_fired(
            Ratio::new(2, 1),
            10,
            Ratio::new(32, 100)
        ));
        assert!(!kill_specialize_fired(
            Ratio::new(12, 10),
            60,
            Ratio::new(1, 3)
        ));
        assert!(
            kill_fleet_fired(Ratio::new(32, 100), Ratio::new(2, 1))
                && kill_fleet_fired(Ratio::new(1, 2), Ratio::new(129, 100))
        );
        assert!(!kill_fleet_fired(Ratio::new(1, 3), Ratio::new(13, 10)));
        for (id, words) in [
            ("KILL-TREEOP", &["below 1.15", "64 degrees of freedom"][..]),
            ("KILL-FAMILYLANE", &["below 1.15"][..]),
            (KILL_PHYLUM, &["below 0.5", "more than eight buckets"][..]),
            ("KILL-QUOTIENT", &["less than 5%"][..]),
            (KILL_FILM, &["fewer than 10%", "more than 5%"][..]),
            (KILL_ADVECT, &["more than 15%", "0.95 or above"][..]),
            (
                "KILL-LIVING",
                &["at least 90%", "181 rigid worlds at 5% activity"][..],
            ),
            (KILL_POOL, &["below 1.5"][..]),
            ("KILL-RETROFIT", &["fewer than 30%", "more than 10%"][..]),
            ("KILL-KIR", &["more than 20%"][..]),
            ("KILL-MEGA", &["below 2.0"][..]),
            (
                "KILL-SPECIALIZE",
                &["below 1.2", "more than 60 s", "under one third"][..],
            ),
            ("KILL-PARITY", &["below 0.33"][..]),
            ("KILL-SHARD", &["below 1.6"][..]),
            ("KILL-FLEET", &["g < 1/3", "below 1.3"][..]),
        ] {
            for w in words {
                assert!(seed(id).trigger.contains(w), "{id} states {w}");
            }
        }
    }
}
