#![deny(unsafe_code)]

//! Fallback ledger of the twenty-five kill gates defined by subsections added after the register
//! tables were compiled (`N40-29`, §40.8, §40.9, §40.1 rule 2, §45.12).
//!
//! Incorporates Round-4 review notes on `N40-29`:
//! - Slice F-U16c: `N16cp4-01` takes `KILL-LOOPELIM`'s M3 re-read (`docs/adr/ADR-KILL-LOOPELIM-M3.md`)
//!   beside `N17bp1-01` for `KILL-LIMBKERNEL` (`docs/adr/ADR-KILL-LIMBKERNEL-M3.md`).
//! - Slice S-10: `KILL-VISIBILITY`'s `reads` names `N20a-35`'s `PILOT-SENSE-02` record beside
//!   `GATE-SENS-17` so `N40-30`'s two-time exception admits `N20b-36` and `N20b-37`.
//! - Slice S-18: `KILL-ENSEMBLE` carries `scope_kind = "backend"` so `N27b-29` can record per-device
//!   entries (`scope = "backend:<tier>"`).
//!
//! [`SEEDS`] is the defining-subsection text of all twenty-five rows, byte for byte; one row,
//! `KILL-LOOPELIM`, adds its pilot clause by dated `trigger` amendment `AMD-0018`
//! ([`LOOPELIM_ADDED_TRIGGER`], [`current_trigger`]). [`IDS_PATH`] is the `--live --ids` list of
//! all twenty-five rows with the hash of each row's current text. [`BESIDE`] maps each row to the
//! neighbour gate(s) whose milestone fixes `decided` (with the two documented exceptions
//! `KILL-EXPODOMAIN` and `KILL-COUPLING`).
//!
//! Determinism class D0: pure functions over their inputs; zero `unsafe`; prints nothing (rule L-7).

use super::LedgerSeed;
use crate::register::kill::{KillMode, KillOutcome, ScopeKind};

/// Repository-relative path of this group's `--live --ids` list (`<KILL-ID> <kill_row_seed_hash>`).
pub const IDS_PATH: &str = "crates/frob-conformance/tests/fixtures/kill_ledger/late.ids";

pub const KILL_DEVORACLE: &str = "KILL-DEVORACLE";
pub const KILL_ROWQUEUE: &str = "KILL-ROWQUEUE";
pub const KILL_LOOPELIM: &str = "KILL-LOOPELIM";
pub const KILL_ANCESTOR: &str = "KILL-ANCESTOR";
pub const KILL_LIMBKERNEL: &str = "KILL-LIMBKERNEL";
pub const KILL_MPCRECORD: &str = "KILL-MPCRECORD";
pub const KILL_FOIL: &str = "KILL-FOIL";
pub const KILL_ITEMBANK: &str = "KILL-ITEMBANK";
pub const KILL_EXPODOMAIN: &str = "KILL-EXPODOMAIN";
pub const KILL_ENSEMBLE: &str = "KILL-ENSEMBLE";
pub const KILL_REPLAYPACK: &str = "KILL-REPLAYPACK";
pub const KILL_SKEL_CELL: &str = "KILL-SKEL-CELL";
pub const KILL_VISIBILITY: &str = "KILL-VISIBILITY";
pub const KILL_AUGUR_BRACKET: &str = "KILL-AUGUR-BRACKET";
pub const KILL_SYNTH_REGRESSOR: &str = "KILL-SYNTH-REGRESSOR";
pub const KILL_WEAKVAR: &str = "KILL-WEAKVAR";
pub const KILL_BUDGETCURVE: &str = "KILL-BUDGETCURVE";
pub const KILL_FREEPERIOD: &str = "KILL-FREEPERIOD";
pub const KILL_STRIDESEQ: &str = "KILL-STRIDESEQ";
pub const KILL_COUPLING: &str = "KILL-COUPLING";
pub const KILL_STEPADJOINT: &str = "KILL-STEPADJOINT";
pub const KILL_FARFIELD: &str = "KILL-FARFIELD";
pub const KILL_SOILLIFT: &str = "KILL-SOILLIFT";
pub const KILL_SHORTGRAD: &str = "KILL-SHORTGRAD";
pub const KILL_INTERACT: &str = "KILL-INTERACT";

/// The clause `AMD-0018` appends to `KILL-LOOPELIM`'s seeded trigger (`N40-29` step 3).
pub const LOOPELIM_ADDED_TRIGGER: &str = "or the pilot's falsifier holds";

/// The twenty-five seeded rows (`N40-29` step 1), in step-1 exit order.
pub const SEEDS: &[LedgerSeed] = &[
    // M1 (1)
    LedgerSeed {
        id: KILL_DEVORACLE,
        section: "38.15",
        consumers: &[],
        trigger: "of the first five pilots re-run on the CPU referee, two or more change verdict relative to their development-oracle run",
        fallback: "development-oracle results lose standing as funding evidence; pilots for work packages not yet funded wait for the CPU referee, and packages funded on a reversed pilot are re-decided",
        decided: "M1",
        mode: KillMode::Exit,
        reads: &[],
        reread: &[],
    },
    // M2 (4)
    LedgerSeed {
        id: KILL_ROWQUEUE,
        section: "16.19",
        consumers: &[],
        trigger: "the pilot's falsifier holds; or the measured lower bound is below 1.15; or h ≥ f·(1 − ℓ) on the measured profile; or a digest mismatch survives one repair cycle",
        fallback: "the masked lockstep solve of §16.6 alone, with the ℓ counters kept in the disclosure block of §36.7.",
        decided: "M2",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-KIN-13", "GATE-KIN-08"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_LOOPELIM,
        section: "16.22",
        consumers: &[],
        trigger: "The parity part of GATE-KIN-11 fails on any archetype loop after one repair cycle; or the recognizer matches fewer than half of the closures in the archetype library",
        fallback: "Compliant equality rows on the lockstep tiers and bilateral rows under the transactional profiles, as in §16.12",
        decided: "M2",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-KIN-10", "GATE-KIN-11"],
        reread: &["M3"],
    },
    LedgerSeed {
        id: KILL_ANCESTOR,
        section: "16.23",
        consumers: &[],
        trigger: "The pilot's falsifier holds; or the device gain is below 1.15 on the humanoid and below 1.10 on the quadruped; or more than 20% of battery world-steps take the dense path",
        fallback: "The dense path for 18 to about 60 coordinates as in §16.6; the tree route only where KILL-TREEOP leaves it",
        decided: "M2",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-KIN-11", "GATE-KIN-12", "KILL-TREEOP"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_LIMBKERNEL,
        section: "17.21",
        consumers: &[],
        trigger: "the pilot's falsifier holds; or coverage is below 80% with 16 archetypes; or the gate's ratio fails after one repair cycle",
        fallback: "the table-driven kernel for every design, per-design specialization for survivors under §17.9's own gate, and the limb port interface kept for the tree-operator route and the per-limb caches of §14.6.",
        decided: "M2",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-LIMBKERNEL-01", "GATE-PHYLUM-09"],
        reread: &["M3"],
    },
    // M3 (6)
    LedgerSeed {
        id: KILL_MPCRECORD,
        section: "22.22",
        consumers: &[],
        trigger: "More than 10% of delivered-controller verdicts reverse at the referee; or no named computer meets the deadline in 99% of ticks for any class on the pilot set",
        fallback: "The rule of §22.8 as first written: screening and fallback only. A mission that requires a sampling controller returns `provisional: controller-not-qualifiable` with its screening episodes",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-REFLEX-11"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_FOIL,
        section: "24.20",
        consumers: &[],
        trigger: "Detection below 60%; or findings on more than 30% of clean tasks; or the sampling controller on the actual design finds the same loopholes at the same cost, so foil bodies add nothing",
        fallback: "The in-campaign check on winning episodes only; `task.audit` runs the actual design alone",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-ARENA-11"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_ITEMBANK,
        section: "24.21",
        consumers: &[],
        trigger: "At GATE-ARENA-13 the factor is under 2 for the 20 closest pairs; or coverage falls more than 2 points below nominal; or the held-out prediction is no better than per-item means",
        fallback: "Stratified sampling by interior archetype with proportional allocation, which needs no model",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-ARENA-12", "GATE-ARENA-13"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_EXPODOMAIN,
        section: "24.22",
        consumers: &[],
        trigger: "Under a factor of 2 in contrast variance on the held-out battery; or the automatic choice among couplings picks one that fails the test in any pilot",
        fallback: "The keyed streams of §35.9 as they stand, with explicit per-stream adapters; the four checks are kept as a test",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-ARENA-14"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_ENSEMBLE,
        section: "27.19",
        consumers: &[],
        trigger: "Agreement with double precision below 90%; or fewer than half of the reference failures admitted at any window of 0.5 s or more; or a bulk speedup below 3",
        fallback: "ADR-AUTOPSY-04 as first written: attribution in double precision only, and a failure not reproduced there goes to the artifact guard unattributed",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-AUTOPSY-09"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_REPLAYPACK,
        section: "32.24",
        consumers: &[],
        trigger: "GATE-TETHER-16 fails after one repair cycle, or the page cannot be held to its byte budget",
        fallback: "`run.export` to `.frun`, stills with overlays (`telemetry.stills`) and the live viewer; no single-file packet. The build packet of §31.12 may include a replay packet as an optional file and never depends on one.",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-TETHER-16"],
        reread: &[],
    },
    // M4 (9, including KILL-COUPLING finite clause)
    LedgerSeed {
        id: KILL_SKEL_CELL,
        section: "14.16",
        consumers: &[],
        trigger: "Top-10 recall below 90% or ρ below 0.75 at GATE-SKEL-10: no automatic discard from the screen. One unsound `outer` exclusion: the exclusion rule is suspended under the prune-soundness audit of §28.12",
        fallback: "Tables remain as a sizing report for agents; `design.check` runs its whole-robot analyses as before",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-SKEL-10"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_VISIBILITY,
        section: "20.24",
        consumers: &[],
        trigger: "GATE-SENS-17 fails on both counts, or the pilot attributes under a fifth of estimated-state failures to visibility or geometry",
        fallback: "`sense.visibility` stays as a report and a stage-7 check; mounts are not optimizer variables",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["PILOT-SENSE-02", "GATE-SENS-17"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_AUGUR_BRACKET,
        section: "25.32",
        consumers: &[],
        trigger: "One false stop on the solvable family or in an audited campaign (the audit of §28.12 samples dominated designs and trains them); or less than 3 times at matched decisions; or the label changes the agent's next action in under a tenth of comparisons",
        fallback: "Brackets are printed as advisory labels, no stop is automatic, and designs leave the ladder only by the ladder's own rules",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-AUGUR-28"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_SYNTH_REGRESSOR,
        section: "25.33",
        consumers: &[],
        trigger: "The design-comparison part of GATE-AUGUR-29 fails; or more than 15% of designs infeasible on every library motion pass the mission in closed loop, in which case the motion-count screening signal is withdrawn first",
        fallback: "The mass-placement program of §25.21 and A-24 as they stand; candidates start from class templates",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-AUGUR-29"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_WEAKVAR,
        section: "25.34",
        consumers: &[],
        trigger: "The comparison of the gate fails; or more than 90% of the volume of constraints that read more than six parameters stays unresolved at budget on the reference families",
        fallback: "ADR-AUGUR-06 as first written: a constraint that reads more than six parameters receives no region certificate and is checked pointwise",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-AUGUR-30"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_BUDGETCURVE,
        section: "28.25",
        consumers: &[],
        trigger: "The pilot shows no crossing; or at GATE-ATEL-18 regret at equal compute falls by less than 30%; or J∞ is further from the oracle than J(b_max) for more than half the designs",
        fallback: "Fixed-budget scores, with the saturation index printed as a description and no escalation rule",
        decided: "M4",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-BUDGETCURVE-01", "GATE-ATEL-18"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_FREEPERIOD,
        section: "22.23",
        consumers: &[],
        trigger: "on the gait battery the section and bordered forms disagree beyond tolerance on more than 5% of autonomous orbits after one repair cycle, or the bordered iteration fails to converge on more than a quarter",
        fallback: "autonomous loops are analysed on an event section only; a loop with no transverse event is reported `unsupported` for orbit analysis and goes to finite-disturbance recovery tests, class `Tested`.",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-GAIT-04"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_STRIDESEQ,
        section: "22.24",
        consumers: &[],
        trigger: "the pilot's falsifier holds after one repair cycle, or cycle enumeration exceeds its budget on the reference gaits",
        fallback: "no switching verdict is issued; multi-mode gaits are tested by finite-disturbance recovery over sampled admitted sequences, class `Tested`, and the per-mode multipliers carry the flag `single-mode-only`.",
        decided: "M4",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-STRIDESEQ-01", "GATE-GAIT-05"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_COUPLING,
        section: "25.29",
        consumers: &[],
        trigger: "one violated transported bound that survives a repair cycle, or no skill on the tray fixture with a budget below its slack",
        fallback: "`mission.transport` carries universal claims only, and every chance or expected-value claim is re-measured on the target in the qualification lane of §24.13.",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-AUGUR-25"],
        reread: &["M8"],
    },
    // M6 (4)
    LedgerSeed {
        id: KILL_STEPADJOINT,
        section: "16.21",
        consumers: &[],
        trigger: "the pilot's falsifier fires; or GATE-KIN-10 fails after one repair cycle; or the median cosine on the design corpus is below 0.5 at K = 8",
        fallback: "the paired stencil of §17.13 where its own gate holds, otherwise rank-based search; the response batches of §18.5 keep supplying adjoint columns at a single state.",
        decided: "M6",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-KIN-14", "GATE-KIN-10"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_FARFIELD,
        section: "19.21",
        consumers: &[],
        trigger: "one digest mismatch that survives a repair cycle; or the pilot's falsifier; or no admitted living-world fixture reaches a ≥ 0.8",
        fallback: "the full-replay forks of §27.3, which are exact and need no dependency tracking.",
        decided: "M6",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-FARFIELD-01", "GATE-HAB-15"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_SOILLIFT,
        section: "22.20",
        consumers: &[],
        trigger: "the pilot's falsifier holds; or more than 1% of calibration trajectories contain a contact-mode change inside the declared regime; or the accuracy or cost clause of the gate fails after one repair cycle",
        fallback: "`mpc-sample` on the compiled model, as §22.8 specifies; no lifted model is offered for any other regime.",
        decided: "M6",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-SOILLIFT-01", "GATE-REFLEX-10"],
        reread: &[],
    },
    LedgerSeed {
        id: KILL_SHORTGRAD,
        section: "23.29",
        consumers: &[],
        trigger: "The pilot's falsifier fires, or the gate fails after one repair cycle",
        fallback: "PPO with the paired stencil of §17.13 where that passes its own gate; otherwise derivative-free search over φ",
        decided: "M6",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-SHORTGRAD-01", "GATE-CORTEX-22"],
        reread: &[],
    },
    // M8 (1 + KILL-COUPLING tray clause = 2)
    LedgerSeed {
        id: KILL_INTERACT,
        section: "16.20",
        consumers: &[],
        trigger: "one missed interaction survives a repair cycle; or the certified share is below 0.5 of robot-time on the warehouse fixture",
        fallback: "a multi-robot world is one coupled world under `strict` with island-wise solves and fixed decimation, and a fleet scene beyond its capacity is refused under §18.11.",
        decided: "M8",
        mode: KillMode::Exit,
        reads: &["GATE-KIN-09"],
        reread: &[],
    },
];

/// Neighbour ("gate beside it") mapping from `N40-29` step 1.
pub const BESIDE: &[(&str, &[&str])] = &[
    (KILL_DEVORACLE, &[]),
    (KILL_ROWQUEUE, &["GATE-KIN-08"]),
    (KILL_LOOPELIM, &["GATE-KIN-11"]),
    (KILL_ANCESTOR, &["GATE-KIN-12"]),
    (KILL_LIMBKERNEL, &["GATE-PHYLUM-09"]),
    (KILL_MPCRECORD, &["GATE-REFLEX-11"]),
    (KILL_FOIL, &["GATE-ARENA-11"]),
    (KILL_ITEMBANK, &["GATE-ARENA-12", "GATE-ARENA-13"]),
    (KILL_EXPODOMAIN, &["GATE-ARENA-14"]),
    (KILL_ENSEMBLE, &["GATE-AUTOPSY-09"]),
    (KILL_REPLAYPACK, &["GATE-TETHER-16"]),
    (KILL_SKEL_CELL, &["GATE-SKEL-10"]),
    (KILL_VISIBILITY, &["GATE-SENS-17"]),
    (KILL_AUGUR_BRACKET, &["GATE-AUGUR-28"]),
    (KILL_SYNTH_REGRESSOR, &["GATE-AUGUR-29"]),
    (KILL_WEAKVAR, &["GATE-AUGUR-30"]),
    (KILL_BUDGETCURVE, &["GATE-ATEL-18"]),
    (KILL_FREEPERIOD, &["GATE-GAIT-04"]),
    (KILL_STRIDESEQ, &["GATE-GAIT-05"]),
    (KILL_COUPLING, &["GATE-AUGUR-25"]),
    (KILL_STEPADJOINT, &["GATE-KIN-10"]),
    (KILL_FARFIELD, &["GATE-HAB-15"]),
    (KILL_SOILLIFT, &["GATE-REFLEX-10"]),
    (KILL_SHORTGRAD, &["GATE-CORTEX-22"]),
    (KILL_INTERACT, &["GATE-KIN-09"]),
];

/// Rows of this group decided per scope: `KILL-COUPLING` and `KILL-SYNTH-REGRESSOR` per `clause`,
/// and `KILL-ENSEMBLE` per `backend` (Round-4 review note #2, slice S-18).
pub const SCOPE_KINDS: &[(&str, ScopeKind)] = &[
    (KILL_ENSEMBLE, ScopeKind::Backend),
    (KILL_SYNTH_REGRESSOR, ScopeKind::Clause),
    (KILL_COUPLING, ScopeKind::Clause),
];

/// The ten `pilot-before-funding` rows (nine whose defining row names the pilot, plus
/// `KILL-LOOPELIM` by amendment `AMD-0018`).
pub const PILOT_TRIGGERED: &[&str] = &[
    KILL_ROWQUEUE,
    KILL_LOOPELIM,
    KILL_ANCESTOR,
    KILL_LIMBKERNEL,
    KILL_BUDGETCURVE,
    KILL_STRIDESEQ,
    KILL_STEPADJOINT,
    KILL_FARFIELD,
    KILL_SOILLIFT,
    KILL_SHORTGRAD,
];

/// Current trigger of a seeded row: its seeded text, and for `KILL-LOOPELIM` the pilot clause
/// added by dated amendment `AMD-0018`.
#[must_use]
pub fn current_trigger(seed: &LedgerSeed) -> String {
    if seed.id == KILL_LOOPELIM {
        format!("{}; {LOOPELIM_ADDED_TRIGGER}", seed.trigger)
    } else {
        seed.trigger.to_owned()
    }
}

/// The `scope_kind` a row of this group carries, if any.
#[must_use]
pub fn scope_kind(id: &str) -> Option<ScopeKind> {
    SCOPE_KINDS.iter().find(|(i, _)| *i == id).map(|(_, k)| *k)
}

/// Neighbour gate(s) beside `id` from `N40-29` step 1 (`&[]` for `KILL-DEVORACLE`).
#[must_use]
pub fn beside(id: &str) -> &'static [&'static str] {
    BESIDE
        .iter()
        .find(|(i, _)| *i == id)
        .map_or(&[], |(_, gates)| *gates)
}

// ------------------------------------------------------------------------------------------------
// Rules particular to late kill rows (D0 integer arithmetic, zero floats)
// ------------------------------------------------------------------------------------------------

/// `KILL-DEVORACLE`: of the first five pilots re-run on the CPU referee, two or more change verdict
/// relative to their development-oracle run.
#[must_use]
pub const fn devoracle_fired(reversed: u64, first_five_rerun: u64) -> bool {
    first_five_rerun > 0 && reversed >= 2
}

/// Effective solve route for 18..60 coordinate bodies after `KILL-ANCESTOR` and `KILL-TREEOP`
/// (`N40-29` step 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AncestorRoute {
    /// `KILL-ANCESTOR` did not fire: the ancestor-sparse path ships.
    AncestorSparse,
    /// `KILL-ANCESTOR` fired and `KILL-TREEOP` is already decided `not-fired`: dense path for
    /// 18..60 coordinates, tree route where `KILL-TREEOP` leaves it.
    DenseWithTreeRoute,
    /// `KILL-ANCESTOR` fired and `KILL-TREEOP` is undecided, `fired`, `not-reached`, or `deferred`:
    /// dense path everywhere.
    DenseEverywhere,
}

/// Evaluate `KILL-ANCESTOR`'s fallback route given its own outcome and `KILL-TREEOP`'s outcome
/// (`None` when `KILL-TREEOP` has not been decided yet).
#[must_use]
pub const fn ancestor_effective_route(
    ancestor_outcome: KillOutcome,
    treeop_outcome: Option<KillOutcome>,
) -> AncestorRoute {
    match ancestor_outcome {
        KillOutcome::NotFired => AncestorRoute::AncestorSparse,
        KillOutcome::Fired | KillOutcome::NotReached | KillOutcome::Deferred => {
            match treeop_outcome {
                Some(KillOutcome::NotFired) => AncestorRoute::DenseWithTreeRoute,
                _ => AncestorRoute::DenseEverywhere,
            }
        }
    }
}

/// Effective state of the synthesis regressor lane (`KILL-SYNTH-REGRESSOR`, `N40-29` step 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegressorLaneState {
    /// Neither clause fired: placement lane and motion-count screening signal both stay active.
    LaneAndScreeningActive,
    /// `clause:screening` fired and `clause:comparison` did not: motion-count screening signal is
    /// withdrawn first; placement lane stays active and the fallback is NOT in force.
    ScreeningWithdrawnLaneActive,
    /// `clause:comparison` fired: the lane is removed and the fallback is in force.
    FallbackInForce,
}

/// Evaluate `KILL-SYNTH-REGRESSOR`'s two-clause state from its `clause:screening` and
/// `clause:comparison` outcomes.
#[must_use]
pub const fn regressor_lane_state(
    screening: Option<KillOutcome>,
    comparison: Option<KillOutcome>,
) -> RegressorLaneState {
    if matches!(comparison, Some(KillOutcome::Fired)) {
        RegressorLaneState::FallbackInForce
    } else if matches!(screening, Some(KillOutcome::Fired)) {
        RegressorLaneState::ScreeningWithdrawnLaneActive
    } else {
        RegressorLaneState::LaneAndScreeningActive
    }
}

// ------------------------------------------------------------------------------------------------
// Known-answer threshold checks (`N40-29` Test Plan, exact integer ratios)
// ------------------------------------------------------------------------------------------------

/// Ratio `num / den` of non-negative integers.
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

    /// Exact `self < p / q`.
    #[must_use]
    pub const fn below(self, p: u64, q: u64) -> bool {
        self.den > 0 && (self.num as u128) * (q as u128) < (p as u128) * (self.den as u128)
    }

    /// Exact `self > p / q`.
    #[must_use]
    pub const fn above(self, p: u64, q: u64) -> bool {
        self.den > 0 && (self.num as u128) * (q as u128) > (p as u128) * (self.den as u128)
    }
}

/// `KILL-ROWQUEUE`: measured lower bound below `1.15` (`23 / 20`).
#[must_use]
pub const fn rowqueue_gain_fired(lower_bound: Ratio) -> bool {
    lower_bound.below(23, 20)
}

/// `KILL-INTERACT`: certified share below `0.5` (`1 / 2`) of robot-time on the warehouse fixture.
#[must_use]
pub const fn interact_share_fired(certified_share: Ratio) -> bool {
    certified_share.below(1, 2)
}

/// `KILL-STEPADJOINT`: median cosine on the design corpus below `0.5` (`1 / 2`) at `K = 8`.
#[must_use]
pub const fn stepadjoint_cosine_fired(median_cosine_at_k8: Ratio) -> bool {
    median_cosine_at_k8.below(1, 2)
}

/// `KILL-LOOPELIM`: recognizer matches fewer than half (`1 / 2`) of the closures in the archetype
/// library (`eliminated / total < 1/2`).
#[must_use]
pub const fn loopelim_matched_share_fired(matched: u64, total: u64) -> bool {
    total > 0 && (matched as u128) * 2 < total as u128
}

/// `KILL-ANCESTOR`: device gain below `1.15` on humanoid or below `1.10` on quadruped, or more
/// than `20%` of battery world-steps take the dense path.
#[must_use]
pub const fn ancestor_metrics_fired(
    humanoid_gain: Ratio,
    quadruped_gain: Ratio,
    dense_steps: u64,
    total_steps: u64,
) -> bool {
    humanoid_gain.below(23, 20)
        || quadruped_gain.below(11, 10)
        || (total_steps > 0 && (dense_steps as u128) * 5 > total_steps as u128)
}

/// `KILL-LIMBKERNEL`: coverage below `80%` (`4 / 5`) with at most `16` archetypes.
#[must_use]
pub const fn limbkernel_coverage_fired(covered: u64, total: u64, archetypes: u32) -> bool {
    archetypes <= 16 && total > 0 && (covered as u128) * 5 < (total as u128) * 4
}

/// `KILL-FARFIELD`: no admitted living-world fixture reaches `a >= 0.8` (`4 / 5`).
#[must_use]
pub const fn farfield_share_fired(best_a: Ratio) -> bool {
    best_a.below(4, 5)
}

/// `KILL-VISIBILITY`: pilot attributes under a fifth (`1 / 5`) of estimated-state failures to
/// visibility or geometry.
#[must_use]
pub const fn visibility_pilot_fired(attributed: u64, estimated_state_failures: u64) -> bool {
    estimated_state_failures > 0 && (attributed as u128) * 5 < estimated_state_failures as u128
}

/// `KILL-SOILLIFT`: more than `1%` (`1 / 100`) of calibration trajectories contain a contact-mode
/// change inside the declared regime.
#[must_use]
pub const fn soillift_mode_change_fired(with_mode_change: u64, total: u64) -> bool {
    total > 0 && (with_mode_change as u128) * 100 > total as u128
}

/// `KILL-MPCRECORD`: more than `10%` of delivered-controller verdicts reverse at the referee, or
/// no named computer meets the deadline in `99%` of ticks.
#[must_use]
pub const fn mpcrecord_fired(
    reversed: u64,
    verdicts: u64,
    best_deadline_met: u64,
    ticks: u64,
) -> bool {
    (verdicts > 0 && (reversed as u128) * 10 > verdicts as u128)
        || (ticks > 0 && (best_deadline_met as u128) * 100 < (ticks as u128) * 99)
}

/// `KILL-FOIL`: detection below `60%` (`3 / 5`), or findings on more than `30%` (`3 / 10`) of
/// clean tasks.
#[must_use]
pub const fn foil_metrics_fired(
    detected: u64,
    planted: u64,
    clean_findings: u64,
    clean_tasks: u64,
) -> bool {
    (planted > 0 && (detected as u128) * 5 < (planted as u128) * 3)
        || (clean_tasks > 0 && (clean_findings as u128) * 10 > (clean_tasks as u128) * 3)
}

/// `KILL-ITEMBANK`: factor under `2` for the 20 closest pairs, or coverage falls more than `2`
/// percentage points below nominal (points in basis points, 100 bp = 1 point).
#[must_use]
pub const fn itembank_fired(factor_20_closest: Ratio, shortfall_bp: u64) -> bool {
    factor_20_closest.below(2, 1) || shortfall_bp > 200
}

/// `KILL-EXPODOMAIN`: contrast variance reduction under a factor of `2` on the held-out battery.
#[must_use]
pub const fn expodomain_factor_fired(variance_factor: Ratio) -> bool {
    variance_factor.below(2, 1)
}

/// `KILL-AUGUR-BRACKET`: speedup below `3` times at matched decisions, or label changes the
/// agent's next action in under a tenth (`1 / 10`) of comparisons.
#[must_use]
pub const fn augur_bracket_fired(speedup: Ratio, changed_actions: u64, comparisons: u64) -> bool {
    speedup.below(3, 1) || (comparisons > 0 && (changed_actions as u128) * 10 < comparisons as u128)
}

/// `KILL-SYNTH-REGRESSOR` (`clause:screening`): more than `15%` (`3 / 20`) of designs infeasible
/// on every library motion pass the mission in closed loop.
#[must_use]
pub const fn synth_regressor_screening_fired(passing_infeasible: u64, infeasible: u64) -> bool {
    infeasible > 0 && (passing_infeasible as u128) * 20 > (infeasible as u128) * 3
}

/// `KILL-WEAKVAR`: more than `90%` (`9 / 10`) of the volume of constraints reading more than six
/// parameters stays unresolved at budget.
#[must_use]
pub const fn weakvar_unresolved_fired(unresolved_vol: u64, total_vol: u64) -> bool {
    total_vol > 0 && (unresolved_vol as u128) * 10 > (total_vol as u128) * 9
}

/// `KILL-ENSEMBLE`: agreement with double precision below `90%`, or fewer than half (`1 / 2`) of
/// reference failures admitted at any window >= 0.5 s, or bulk speedup below `3`.
#[must_use]
pub const fn ensemble_fired(
    agreement: Ratio,
    admitted: u64,
    reference_failures: u64,
    bulk_speedup: Ratio,
) -> bool {
    agreement.below(9, 10)
        || (reference_failures > 0 && (admitted as u128) * 2 < reference_failures as u128)
        || bulk_speedup.below(3, 1)
}

/// `KILL-BUDGETCURVE`: regret reduction below `30%` (`3 / 10`), or `J∞` further from the oracle
/// than `J(b_max)` for more than half (`1 / 2`) of designs.
#[must_use]
pub const fn budgetcurve_fired(regret_reduction: Ratio, j_inf_worse: u64, designs: u64) -> bool {
    regret_reduction.below(3, 10) || (designs > 0 && (j_inf_worse as u128) * 2 > designs as u128)
}

/// `KILL-FREEPERIOD`: section and bordered forms disagree on more than `5%` (`1 / 20`) of
/// autonomous orbits, or bordered iteration fails to converge on more than a quarter (`1 / 4`).
#[must_use]
pub const fn freeperiod_fired(disagree: u64, failed_converge: u64, orbits: u64) -> bool {
    orbits > 0
        && ((disagree as u128) * 20 > orbits as u128
            || (failed_converge as u128) * 4 > orbits as u128)
}

/// `KILL-SKEL-CELL`: top-10 recall below `90%` (`9 / 10`) or rank correlation `ρ` below `0.75`
/// (`3 / 4`).
#[must_use]
pub const fn skel_cell_fired(top10_recall: Ratio, rho: Ratio) -> bool {
    top10_recall.below(9, 10) || rho.below(3, 4)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::register::kill::{
        AmendmentField, KillDueContext, SeededKillRow, decisions_in_force, due_kill_gates,
        kill_row_seed_hash,
    };
    use crate::register::late::{LATE_KILL_IDS, check_name_collisions, late_kills_by_exit};
    use crate::register::ledger::seeded_kill_rows;
    use crate::register::row::parse_milestone_ord;
    use crate::register::validate::{
        Register, ValidationContext, is_valid_pilot_id, parse_and_validate_bytes,
    };

    const RHEX: &str = "2929292929292929292929292929292929292929292929292929292929292929";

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

    fn seed(id: &str) -> &'static LedgerSeed {
        SEEDS.iter().find(|s| s.id == id).expect("seeded row")
    }

    /// Replay base: this group's twenty-five seeds, and every other kill row of `reg` at its
    /// current text (excluding rows entered via `introduce` amendments, which replay from their
    /// own amendment).
    fn replay_seeds(reg: &Register) -> BTreeMap<String, SeededKillRow> {
        let introduced: BTreeSet<&str> = reg
            .amendments
            .iter()
            .filter(|a| a.field == AmendmentField::Introduce)
            .map(|a| a.gate.as_str())
            .collect();
        let mut first_old: BTreeMap<(&str, AmendmentField), &str> = BTreeMap::new();
        for a in &reg.amendments {
            if a.field != AmendmentField::Introduce {
                first_old
                    .entry((a.gate.as_str(), a.field))
                    .or_insert(a.old.as_str());
            }
        }
        let mut seeds = seeded_kill_rows(SEEDS);
        for g in reg.gates.iter().filter(|g| g.is_kill()) {
            if seeded_ids().contains(g.id.as_str()) || introduced.contains(g.id.as_str()) {
                continue;
            }
            let trigger = first_old
                .get(&(g.id.as_str(), AmendmentField::Trigger))
                .map_or_else(
                    || g.kill.trigger.clone().unwrap_or_default(),
                    |s| (*s).to_owned(),
                );
            let fallback = first_old
                .get(&(g.id.as_str(), AmendmentField::Fallback))
                .map_or_else(
                    || g.kill.fallback.clone().unwrap_or_default(),
                    |s| (*s).to_owned(),
                );
            seeds.insert(
                g.id.clone(),
                SeededKillRow {
                    trigger,
                    fallback,
                    decided: g.kill.decided.clone(),
                    mode: g.kill.mode,
                    reads: g.kill.reads.clone(),
                },
            );
        }
        seeds
    }

    fn seeded_ctx(reg: &Register) -> ValidationContext {
        let mut ctx = ValidationContext::default();
        ctx.kill.seeded_kill_rows = Some(replay_seeds(reg));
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

    fn entry(id: &str, exit: &str, scope: Option<&str>, outcome: &str) -> String {
        let scope = scope
            .map(|s| format!("scope = \"{s}\", "))
            .unwrap_or_default();
        format!(
            "{{ exit = \"{exit}\", {scope}outcome = \"{outcome}\", adr = \"docs/adr/ADR-{id}-{exit}.md\", date = \"2027-04-01\", session = \"s-decide\", receipts = [\"{RHEX}\"] }}"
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

    fn without_field_line(text: &str, id: &str, line_prefix: &str) -> String {
        let at = text.find(&format!("id = \"{id}\"\n")).expect("row present");
        let end = text[at..].find("\n\n").map_or(text.len(), |e| at + e + 1);
        let row = &text[at..end];
        let mut removed = false;
        let filtered: String = row
            .lines()
            .filter(|l| {
                if l.starts_with(line_prefix) {
                    removed = true;
                    false
                } else {
                    true
                }
            })
            .map(|l| format!("{l}\n"))
            .collect();
        assert!(removed, "expected `{line_prefix}` on {id}");
        format!("{}{filtered}{}", &text[..at], &text[end..])
    }

    fn without_amendment(text: &str, gate: &str, field: &str) -> String {
        let marker = "\n[[amendment]]\n";
        let mut starts: Vec<usize> = text.match_indices(marker).map(|(i, _)| i + 1).collect();
        starts.push(text.len());
        for w in starts.windows(2) {
            let block = &text[w[0]..w[1]];
            if block.contains(&format!("gate = \"{gate}\"\n"))
                && block.contains(&format!("field = \"{field}\"\n"))
            {
                return format!("{}{}", &text[..w[0]], &text[w[1]..]);
            }
        }
        panic!("no {field} amendment for {gate}");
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
    fn twenty_five_rows() {
        assert_eq!(SEEDS.len(), 25);
        assert_eq!(seeded_ids().len(), 25, "seed identifiers are unique");
        assert_eq!(BESIDE.len(), 25);
        let late_ids: Vec<&str> = SEEDS.iter().map(|s| s.id).collect();
        assert_eq!(
            late_ids.as_slice(),
            LATE_KILL_IDS,
            "SEEDS must match N40-10 LATE_KILL_IDS in order"
        );

        let reg = committed();
        for s in SEEDS {
            let rows: Vec<_> = reg.gates.iter().filter(|g| g.id == s.id).collect();
            assert_eq!(rows.len(), 1, "{} must appear once in register", s.id);
            let g = rows[0];
            assert!(
                g.is_kill() && g.kill.mode_explicit,
                "{} is a kill record with explicit mode",
                s.id
            );
            assert!(
                g.kill.decided.as_deref().is_some_and(|d| !d.is_empty()),
                "{} has non-empty decided",
                s.id
            );
            assert!(g.kill.decisions.is_empty(), "{} starts undecided", s.id);
            assert_eq!(g.kill.scope_kind, scope_kind(s.id), "{} scope_kind", s.id);
        }

        // Only KILL-COUPLING (clause), KILL-SYNTH-REGRESSOR (clause), and KILL-ENSEMBLE (backend,
        // Round-4 review note #2 slice S-18) carry scope_kind.
        let scoped: Vec<(&str, ScopeKind)> = SEEDS
            .iter()
            .filter_map(|s| {
                reg.get(s.id)
                    .expect("row")
                    .kill
                    .scope_kind
                    .map(|k| (s.id, k))
            })
            .collect();
        assert_eq!(scoped.as_slice(), SCOPE_KINDS);

        // Non-pilot rows have mode = exit; the 10 pilot-triggered rows have mode = pilot-before-funding.
        let pilot_set: BTreeSet<&str> = PILOT_TRIGGERED.iter().copied().collect();
        for s in SEEDS {
            let want = if pilot_set.contains(s.id) {
                KillMode::PilotBeforeFunding
            } else {
                KillMode::Exit
            };
            assert_eq!(reg.get(s.id).expect("row").kill.mode, want, "{} mode", s.id);
        }
    }

    #[test]
    fn text_equals_defining_row() {
        let reg = committed();
        for s in SEEDS {
            let g = reg.get(s.id).expect("row present");
            assert_eq!(
                g.kill.trigger.as_deref(),
                Some(current_trigger(s).as_str()),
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
            assert_eq!(g.section, s.section, "{} section", s.id);
            assert_eq!(g.consumers, s.consumers, "{} consumers", s.id);
        }

        // Every seeded row also matches the full defining subsection in COMPREHENSIVE_PLAN.
        let plan =
            fs::read_to_string(repo_root().join("COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS.md"))
                .expect("read plan");
        let findings = crate::register::late::check_no_truncated_brief(&reg, &plan);
        assert!(
            findings.is_empty(),
            "late kill rows must match defining subsections without truncation: {findings:?}"
        );

        // The `--live --ids` list carries all 25 rows with the exact BLAKE3 hash of current text.
        let list = fs::read_to_string(repo_root().join(IDS_PATH)).expect("read late.ids");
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
            .map(|s| {
                (
                    s.id.to_owned(),
                    kill_row_seed_hash(&current_trigger(s), s.fallback),
                )
            })
            .collect();
        assert_eq!(
            listed, want,
            "{IDS_PATH} must list every row with the hash of its current text"
        );
        for s in SEEDS.iter().filter(|s| s.id != KILL_LOOPELIM) {
            assert_eq!(
                kill_row_seed_hash(&current_trigger(s), s.fallback),
                s.seed_hash(),
                "{}",
                s.id
            );
        }

        // Amendment replay from SEEDS is clean.
        let ctx = seeded_ctx(&reg);
        let text = gates_text();
        if let Err(v) = parse_and_validate_bytes(text.as_bytes(), "registries/gates.toml", &ctx) {
            let ours: Vec<_> = v
                .iter()
                .filter(|x| {
                    x.gate_id
                        .as_deref()
                        .is_some_and(|i| seeded_ids().contains(i))
                })
                .collect();
            assert!(ours.is_empty(), "replay from seeds must be clean: {ours:?}");
        }

        // RC-11: one hand-edited word of a seeded fallback is caught naming row and field.
        let anchor = "no single-file packet";
        assert_eq!(text.matches(anchor).count(), 1);
        let edited = text.replacen(anchor, "no single-file archive", 1);
        let errs = parse_and_validate_bytes(edited.as_bytes(), "rc11.toml", &ctx)
            .expect_err("hand edit must be caught");
        assert!(
            errs.iter().any(|v| {
                v.gate_id.as_deref() == Some(KILL_REPLAYPACK)
                    && v.field.as_deref() == Some("fallback")
                    && v.reason == "changed-without-amendment"
            }),
            "hand edit of KILL-REPLAYPACK fallback must name row and field: {errs:?}"
        );
    }

    #[test]
    fn decided_by_exit() {
        let reg = committed();
        let per = late_kills_by_exit(&reg);
        assert_eq!(
            per,
            [0, 1, 4, 6, 9, 0, 4, 0, 2],
            "N40-29 step 2 counts M0..M8"
        );
        assert_eq!(
            per.iter().sum::<usize>(),
            26,
            "26 decisions for 25 late kill gates"
        );

        // Also verify directly from SEEDS (decided + clause-scoped rereads).
        let mut from_seeds = [0usize; 9];
        for s in SEEDS {
            from_seeds[parse_milestone_ord(s.decided).expect("m") as usize] += 1;
            if scope_kind(s.id) == Some(ScopeKind::Clause) {
                for rr in s.reread {
                    from_seeds[parse_milestone_ord(rr).expect("m") as usize] += 1;
                }
            }
        }
        assert_eq!(from_seeds, [0, 1, 4, 6, 9, 0, 4, 0, 2]);

        // Due sets across M0..M8 add the two M3 re-read entries (KILL-LOOPELIM, KILL-LIMBKERNEL)
        // beside M3's 6 decisions -> [0, 1, 4, 8, 9, 0, 4, 0, 2].
        let due_counts: Vec<usize> = (0..=8)
            .map(|m| {
                due_kill_gates(&reg, &format!("M{m}"), &KillDueContext::default())
                    .iter()
                    .filter(|i| seeded_ids().contains(i.gate_id.as_str()))
                    .count()
            })
            .collect();
        assert_eq!(due_counts, vec![0, 1, 4, 8, 9, 0, 4, 0, 2]);
    }

    #[test]
    fn neighbour_rule_applied() {
        let reg = committed();
        for s in SEEDS {
            let neighbours = beside(s.id);
            if s.id == KILL_DEVORACLE {
                assert!(
                    neighbours.is_empty(),
                    "KILL-DEVORACLE has no neighbour gate"
                );
                assert_eq!(s.decided, "M1");
                continue;
            }
            assert!(
                !neighbours.is_empty(),
                "{} must name its neighbour gate(s)",
                s.id
            );

            // Every neighbour gate is present in the register and named in the kill row's reads.
            for &ng_id in neighbours {
                assert!(
                    s.reads.contains(&ng_id),
                    "{} reads must include neighbour gate {ng_id}",
                    s.id
                );
                let ng = reg
                    .get(ng_id)
                    .unwrap_or_else(|| panic!("neighbour {ng_id} of {} absent", s.id));
                let part_ms: Vec<&str> = ng.parts.iter().map(|p| p.milestone.as_str()).collect();
                if s.id == KILL_EXPODOMAIN {
                    // Documented exception 1: GATE-ARENA-14 has parts at M2 and M3; decided at M3
                    // (the exit at which the gate's last part is due).
                    assert!(part_ms.contains(&"M2") && part_ms.contains(&"M3"));
                    assert_eq!(s.decided, "M3");
                } else if s.id == KILL_COUPLING {
                    // Documented exception 2: GATE-AUGUR-25 has finite part at M4 and tray part at
                    // M8; decided at M4 with reread = ["M8"].
                    assert!(part_ms.contains(&"M4") && part_ms.contains(&"M8"));
                    assert_eq!(s.decided, "M4");
                    assert_eq!(s.reread, &["M8"]);
                } else {
                    let latest = ng
                        .parts
                        .iter()
                        .filter_map(|p| {
                            parse_milestone_ord(&p.milestone).map(|o| (o, &p.milestone))
                        })
                        .max_by_key(|(o, _)| *o)
                        .map(|(_, m)| m.as_str())
                        .or(ng.milestone.as_deref())
                        .unwrap_or("");
                    assert_eq!(
                        s.decided, latest,
                        "{} decided ({}) must equal neighbour {ng_id} milestone ({latest})",
                        s.id, s.decided
                    );
                }
            }
        }

        // RC-43: removing `decided` from a late kill gate fails validation naming the row.
        let text = gates_text();
        let no_decided = without_field_line(&text, KILL_FOIL, "decided = ");
        let reasons = reasons_for(&no_decided, &ValidationContext::default(), KILL_FOIL);
        assert!(
            reasons.iter().any(|r| r == "kill-missing-decided"),
            "missing decided on late kill row must fail RC-43: {reasons:?}"
        );
    }

    #[test]
    fn devoracle_threshold() {
        assert!(!devoracle_fired(0, 5), "0 of 5 reversed -> not fired");
        assert!(!devoracle_fired(1, 5), "1 of 5 reversed -> not fired");
        assert!(devoracle_fired(2, 5), "2 of 5 reversed -> fired");
        assert!(devoracle_fired(5, 5), "5 of 5 reversed -> fired");
        assert!(!devoracle_fired(0, 0), "0 pilots run -> not fired");
    }

    #[test]
    fn ancestor_reads_treeop() {
        let reg = committed();
        let anc = reg.get(KILL_ANCESTOR).expect("KILL-ANCESTOR");
        assert!(
            anc.kill.reads.iter().any(|r| r == "KILL-TREEOP"),
            "KILL-ANCESTOR reads must name KILL-TREEOP: {:?}",
            anc.kill.reads
        );
        assert!(
            reg.get("KILL-TREEOP").is_some(),
            "KILL-TREEOP must exist in register"
        );

        // Fallback logic: if KILL-TREEOP is undecided (or fired), ancestor falls back to dense
        // everywhere; only when KILL-TREEOP is decided not-fired does the tree route remain.
        assert_eq!(
            ancestor_effective_route(KillOutcome::NotFired, None),
            AncestorRoute::AncestorSparse
        );
        assert_eq!(
            ancestor_effective_route(KillOutcome::Fired, None),
            AncestorRoute::DenseEverywhere
        );
        assert_eq!(
            ancestor_effective_route(KillOutcome::Fired, Some(KillOutcome::Fired)),
            AncestorRoute::DenseEverywhere
        );
        assert_eq!(
            ancestor_effective_route(KillOutcome::Fired, Some(KillOutcome::NotReached)),
            AncestorRoute::DenseEverywhere
        );
        assert_eq!(
            ancestor_effective_route(KillOutcome::Fired, Some(KillOutcome::NotFired)),
            AncestorRoute::DenseWithTreeRoute
        );

        // When KILL-TREEOP fires at M5, due_kill_gates surfaces KILL-ANCESTOR via `follows`.
        let text = with_decisions(
            &gates_text(),
            "KILL-TREEOP",
            &[entry("KILL-TREEOP", "M5", None, "fired")],
        );
        let reg_fired = load(&text, &ValidationContext::default()).expect("load with treeop fired");
        let m5_due = due_kill_gates(&reg_fired, "M5", &KillDueContext::default());
        let anc_due = m5_due
            .iter()
            .find(|i| i.gate_id == KILL_ANCESTOR)
            .expect("KILL-ANCESTOR due at M5 following KILL-TREEOP fired");
        assert_eq!(anc_due.follows.as_deref(), Some("KILL-TREEOP"));
    }

    #[test]
    fn expodomain_is_not_exposure() {
        let reg = committed();
        let expo = reg.get(KILL_EXPODOMAIN).expect("KILL-EXPODOMAIN");
        let exposure = reg.get("KILL-EXPOSURE").expect("KILL-EXPOSURE");
        assert_eq!(
            expo.section, "24.22",
            "KILL-EXPODOMAIN owner is Arena 24.22"
        );
        assert_eq!(
            exposure.section, "20.21",
            "KILL-EXPOSURE owner is Sensorium 20.21"
        );
        assert!(check_name_collisions(&reg).is_empty());

        // Planted RC-35: confusing KILL-EXPODOMAIN with Sensorium's KILL-EXPOSURE fails load.
        let text = gates_text();
        let at = text
            .find("id = \"KILL-EXPODOMAIN\"\n")
            .expect("KILL-EXPODOMAIN row");
        let end = text[at..].find("\n\n").map_or(text.len(), |e| at + e + 1);
        let bad_row = text[at..end].replacen("section = \"24.22\"", "section = \"20.21\"", 1);
        assert_ne!(&text[at..end], bad_row);
        let planted = format!("{}{bad_row}{}", &text[..at], &text[end..]);
        let reasons = reasons_for(&planted, &ValidationContext::default(), KILL_EXPODOMAIN);
        assert!(
            reasons.iter().any(|r| r == "kill-name-collision"),
            "confusing KILL-EXPODOMAIN with KILL-EXPOSURE must fail load (RC-35): {reasons:?}"
        );
    }

    #[test]
    fn coupling_two_clauses() {
        let reg = committed();
        let row = reg.get(KILL_COUPLING).expect("KILL-COUPLING");
        assert_eq!(row.kill.scope_kind, Some(ScopeKind::Clause));
        assert_eq!(row.kill.decided.as_deref(), Some("M4"));
        assert_eq!(row.kill.reread, vec!["M8".to_owned()]);
        assert_eq!(due_exits(&reg, KILL_COUPLING), vec![4, 8]);

        // Record clause:finite not-fired at M4, then clause:tray fired at M8; the M8 tray entry
        // must leave the M4 finite entry in force independently.
        let text = with_decisions(
            &gates_text(),
            KILL_COUPLING,
            &[
                entry(KILL_COUPLING, "M4", Some("clause:finite"), "not-fired"),
                entry(KILL_COUPLING, "M8", Some("clause:tray"), "fired"),
            ],
        );
        let loaded = load(&text, &ValidationContext::default()).expect("two-clause coupling loads");
        let in_force = decisions_in_force(loaded.get(KILL_COUPLING).expect("row"), &loaded);
        assert_eq!(in_force.len(), 2);
        assert_eq!(
            in_force
                .get(&Some("clause:finite".to_owned()))
                .expect("finite in force")
                .outcome,
            KillOutcome::NotFired
        );
        assert_eq!(
            in_force
                .get(&Some("clause:tray".to_owned()))
                .expect("tray in force")
                .outcome,
            KillOutcome::Fired
        );
    }

    #[test]
    fn regressor_two_clauses() {
        let reg = committed();
        let row = reg.get(KILL_SYNTH_REGRESSOR).expect("KILL-SYNTH-REGRESSOR");
        assert_eq!(row.kill.scope_kind, Some(ScopeKind::Clause));
        assert_eq!(row.kill.decided.as_deref(), Some("M4"));
        assert_eq!(due_exits(&reg, KILL_SYNTH_REGRESSOR), vec![4]);

        // `clause:screening` fired and `clause:comparison` not-fired at M4 both load and leave the
        // lane's fallback out of force (only the motion-count screening signal is withdrawn).
        let entries = [
            entry(
                KILL_SYNTH_REGRESSOR,
                "M4",
                Some("clause:screening"),
                "fired",
            ),
            entry(
                KILL_SYNTH_REGRESSOR,
                "M4",
                Some("clause:comparison"),
                "not-fired",
            ),
        ];
        let text = with_decisions(&gates_text(), KILL_SYNTH_REGRESSOR, &entries);
        let loaded =
            load(&text, &ValidationContext::default()).expect("two-clause regressor loads");
        let in_force = decisions_in_force(loaded.get(KILL_SYNTH_REGRESSOR).expect("row"), &loaded);
        let screening = in_force
            .get(&Some("clause:screening".to_owned()))
            .map(|d| d.outcome);
        let comparison = in_force
            .get(&Some("clause:comparison".to_owned()))
            .map(|d| d.outcome);
        assert_eq!(screening, Some(KillOutcome::Fired));
        assert_eq!(comparison, Some(KillOutcome::NotFired));
        assert_eq!(
            regressor_lane_state(screening, comparison),
            RegressorLaneState::ScreeningWithdrawnLaneActive,
            "screening fired + comparison not-fired must leave fallback out of force"
        );
        assert_eq!(
            regressor_lane_state(Some(KillOutcome::Fired), Some(KillOutcome::Fired)),
            RegressorLaneState::FallbackInForce
        );

        // Same entries on a copy of the row without `scope_kind` -> `decision-scope-invalid`.
        let no_scope = without_field_line(&text, KILL_SYNTH_REGRESSOR, "scope_kind = ");
        let reasons = reasons_for(
            &no_scope,
            &ValidationContext::default(),
            KILL_SYNTH_REGRESSOR,
        );
        assert!(
            reasons.iter().any(|r| r == "decision-scope-invalid"),
            "scoped entries without scope_kind must fail decision-scope-invalid: {reasons:?}"
        );
    }

    #[test]
    fn ten_pilot_rows() {
        let reg = committed();
        let pilot_rows: Vec<&str> = SEEDS
            .iter()
            .filter(|s| reg.get(s.id).expect("row").kill.mode == KillMode::PilotBeforeFunding)
            .map(|s| s.id)
            .collect();
        assert_eq!(
            pilot_rows.len(),
            10,
            "exactly ten late kill rows have mode pilot-before-funding"
        );
        assert_eq!(pilot_rows.as_slice(), PILOT_TRIGGERED);

        // Every pilot-triggered row names a valid PILOT-* record beside its gate(s).
        for &id in PILOT_TRIGGERED {
            let g = reg.get(id).expect("row");
            let pilots: Vec<&str> = g
                .kill
                .reads
                .iter()
                .map(String::as_str)
                .filter(|r| r.starts_with("PILOT-"))
                .collect();
            assert_eq!(
                pilots.len(),
                1,
                "{id} must name its pilot record in reads: {:?}",
                g.kill.reads
            );
            assert!(
                is_valid_pilot_id(pilots[0]),
                "{id} pilot ID `{}` must satisfy N38a-09 grammar",
                pilots[0]
            );
            for &ng in beside(id) {
                assert!(
                    g.kill.reads.iter().any(|r| r == ng),
                    "{id} reads must keep neighbour gate {ng}: {:?}",
                    g.kill.reads
                );
            }
        }

        // Explicitly verify KILL-BUDGETCURVE's reads (`PILOT-BUDGETCURVE-01` and `GATE-ATEL-18`).
        let bc = reg.get(KILL_BUDGETCURVE).expect("KILL-BUDGETCURVE");
        assert_eq!(
            bc.kill.reads,
            vec!["PILOT-BUDGETCURVE-01".to_owned(), "GATE-ATEL-18".to_owned()]
        );

        // Round-4 review note #1 (slice S-10): KILL-VISIBILITY stays mode `exit` and names
        // N20a-35's PILOT-SENSE record beside GATE-SENS-17.
        let vis = reg.get(KILL_VISIBILITY).expect("KILL-VISIBILITY");
        assert_eq!(vis.kill.mode, KillMode::Exit);
        assert_eq!(
            vis.kill.reads,
            vec!["PILOT-SENSE-02".to_owned(), "GATE-SENS-17".to_owned()]
        );
        assert!(is_valid_pilot_id("PILOT-SENSE-02"));
    }

    #[test]
    fn loopelim_amended_trigger() {
        let reg = committed();
        let s = seed(KILL_LOOPELIM);
        let row = reg.get(KILL_LOOPELIM).expect("KILL-LOOPELIM");

        // The seeded hash equals the defining row's (§16.22) hash.
        let defining_trigger = "The parity part of GATE-KIN-11 fails on any archetype loop after one repair cycle; or the recognizer matches fewer than half of the closures in the archetype library";
        let defining_fallback = "Compliant equality rows on the lockstep tiers and bilateral rows under the transactional profiles, as in §16.12";
        assert_eq!(
            s.seed_hash(),
            kill_row_seed_hash(defining_trigger, defining_fallback),
            "KILL-LOOPELIM seeded hash must equal the defining row's"
        );

        // Exactly one trigger amendment (`AMD-0018`), dated before any receipt of PILOT-KIN-10 or
        // GATE-KIN-11, replaying to the three-clause current text.
        let amds: Vec<_> = reg
            .amendments
            .iter()
            .filter(|a| a.gate == KILL_LOOPELIM)
            .collect();
        assert_eq!(amds.len(), 1, "KILL-LOOPELIM must have one amendment");
        assert_eq!(amds[0].field, AmendmentField::Trigger);
        assert_eq!(amds[0].old, defining_trigger);
        assert_eq!(amds[0].new, current_trigger(s));
        assert!(
            amds[0].new.contains(LOOPELIM_ADDED_TRIGGER),
            "replayed trigger must carry the pilot clause"
        );
        assert_eq!(row.kill.trigger.as_deref(), Some(amds[0].new.as_str()));

        // Replay from SEEDS passes cleanly when the amendment is present.
        let ctx = seeded_ctx(&reg);
        let text = gates_text();
        assert!(
            reasons_for(&text, &ctx, KILL_LOOPELIM).is_empty(),
            "KILL-LOOPELIM with its trigger amendment must replay cleanly"
        );

        // The same pilot clause written directly into the row with no amendment ->
        // `changed-without-amendment`.
        let without_amd = without_amendment(&text, KILL_LOOPELIM, "trigger");
        let reasons = reasons_for(&without_amd, &ctx, KILL_LOOPELIM);
        assert!(
            reasons.iter().any(|r| r == "changed-without-amendment"),
            "pilot clause on KILL-LOOPELIM without amendment must fail changed-without-amendment: {reasons:?}"
        );

        // RC-10: if an earlier receipt exists for PILOT-KIN-10 or GATE-KIN-11 before AMD-0018's
        // date, validation refuses `amended-after-measurement`.
        let mut late_ctx = ctx;
        late_ctx
            .kill
            .gate_earliest_receipt_ts
            .insert("GATE-KIN-11".to_owned(), "2026-01-01T00:00:00Z".to_owned());
        let late_reasons = reasons_for(&text, &late_ctx, KILL_LOOPELIM);
        assert!(
            late_reasons
                .iter()
                .any(|r| r == "amended-after-measurement"),
            "amendment dated after GATE-KIN-11 receipt must fail amended-after-measurement: {late_reasons:?}"
        );
    }

    #[test]
    fn reread_m3() {
        let reg = committed();
        for id in [KILL_LOOPELIM, KILL_LIMBKERNEL] {
            let row = reg.get(id).expect("row");
            assert_eq!(row.kill.decided.as_deref(), Some("M2"), "{id} decided M2");
            assert_eq!(row.kill.reread, vec!["M3".to_owned()], "{id} reread M3");
            assert_eq!(
                due_exits(&reg, id),
                vec![2, 3],
                "{id} must be due at M2 and M3 and at no other exit"
            );
        }
        // `decided_by_exit` is unchanged by the two M3 re-read entries (still 26 decisions,
        // M3 = 6).
        assert_eq!(late_kills_by_exit(&reg), [0, 1, 4, 6, 9, 0, 4, 0, 2]);
        assert_eq!(late_kills_by_exit(&reg).iter().sum::<usize>(), 26);
    }

    /// Round-4 review note #2 (slice S-18): `KILL-ENSEMBLE` carries `scope_kind = "backend"` so
    /// `N27b-29` can record per-device-family decisions (`backend:gpu-cuda`, `backend:gpu-metal`).
    #[test]
    fn ensemble_per_backend() {
        let reg = committed();
        let row = reg.get(KILL_ENSEMBLE).expect("KILL-ENSEMBLE");
        assert_eq!(row.kill.scope_kind, Some(ScopeKind::Backend));

        let scoped_text = with_decisions(
            &gates_text(),
            KILL_ENSEMBLE,
            &[
                entry(KILL_ENSEMBLE, "M3", Some("backend:gpu-cuda"), "not-fired"),
                entry(KILL_ENSEMBLE, "M3", Some("backend:gpu-metal"), "fired"),
            ],
        );
        let loaded =
            load(&scoped_text, &ValidationContext::default()).expect("per-backend entries load");
        let in_force = decisions_in_force(loaded.get(KILL_ENSEMBLE).expect("row"), &loaded);
        assert_eq!(in_force.len(), 2);
        assert_eq!(
            in_force
                .get(&Some("backend:gpu-cuda".to_owned()))
                .expect("cuda")
                .outcome,
            KillOutcome::NotFired
        );
        assert_eq!(
            in_force
                .get(&Some("backend:gpu-metal".to_owned()))
                .expect("metal")
                .outcome,
            KillOutcome::Fired
        );

        // Unscoped decision entry on KILL-ENSEMBLE fails `decision-scope-invalid`.
        let unscoped = with_decisions(
            &gates_text(),
            KILL_ENSEMBLE,
            &[entry(KILL_ENSEMBLE, "M3", None, "not-fired")],
        );
        let reasons = reasons_for(&unscoped, &ValidationContext::default(), KILL_ENSEMBLE);
        assert!(
            reasons.iter().any(|r| r == "decision-scope-invalid"),
            "unscoped entry on backend-scoped KILL-ENSEMBLE must fail: {reasons:?}"
        );
    }

    /// Known-answer thresholds listed in `N40-29` Test Plan.
    #[test]
    fn known_answer_thresholds() {
        assert!(rowqueue_gain_fired(Ratio::new(114, 100)));
        assert!(!rowqueue_gain_fired(Ratio::new(115, 100)));

        assert!(interact_share_fired(Ratio::new(49, 100)));
        assert!(!interact_share_fired(Ratio::new(50, 100)));

        assert!(stepadjoint_cosine_fired(Ratio::new(49, 100)));
        assert!(!stepadjoint_cosine_fired(Ratio::new(50, 100)));

        assert!(loopelim_matched_share_fired(8, 18));
        assert!(!loopelim_matched_share_fired(9, 18));

        assert!(!ancestor_metrics_fired(
            Ratio::new(115, 100),
            Ratio::new(110, 100),
            20,
            100
        ));
        assert!(ancestor_metrics_fired(
            Ratio::new(114, 100),
            Ratio::new(110, 100),
            20,
            100
        ));
        assert!(ancestor_metrics_fired(
            Ratio::new(115, 100),
            Ratio::new(109, 100),
            20,
            100
        ));
        assert!(ancestor_metrics_fired(
            Ratio::new(115, 100),
            Ratio::new(110, 100),
            21,
            100
        ));

        assert!(limbkernel_coverage_fired(79, 100, 16));
        assert!(!limbkernel_coverage_fired(80, 100, 16));

        assert!(farfield_share_fired(Ratio::new(79, 100)));
        assert!(!farfield_share_fired(Ratio::new(80, 100)));

        assert!(visibility_pilot_fired(19, 100));
        assert!(!visibility_pilot_fired(20, 100));

        assert!(soillift_mode_change_fired(2, 100));
        assert!(!soillift_mode_change_fired(1, 100));

        assert!(!mpcrecord_fired(10, 100, 99, 100));
        assert!(mpcrecord_fired(11, 100, 99, 100));
        assert!(mpcrecord_fired(10, 100, 98, 100));

        assert!(!foil_metrics_fired(60, 100, 30, 100));
        assert!(foil_metrics_fired(59, 100, 30, 100));
        assert!(foil_metrics_fired(60, 100, 31, 100));

        assert!(!itembank_fired(Ratio::new(2, 1), 200));
        assert!(itembank_fired(Ratio::new(199, 100), 200));
        assert!(itembank_fired(Ratio::new(2, 1), 201));

        assert!(expodomain_factor_fired(Ratio::new(199, 100)));
        assert!(!expodomain_factor_fired(Ratio::new(2, 1)));

        assert!(!augur_bracket_fired(Ratio::new(3, 1), 10, 100));
        assert!(augur_bracket_fired(Ratio::new(299, 100), 10, 100));
        assert!(augur_bracket_fired(Ratio::new(3, 1), 9, 100));

        assert!(synth_regressor_screening_fired(16, 100));
        assert!(!synth_regressor_screening_fired(15, 100));

        assert!(weakvar_unresolved_fired(91, 100));
        assert!(!weakvar_unresolved_fired(90, 100));

        assert!(!ensemble_fired(
            Ratio::new(90, 100),
            50,
            100,
            Ratio::new(3, 1)
        ));
        assert!(ensemble_fired(
            Ratio::new(89, 100),
            50,
            100,
            Ratio::new(3, 1)
        ));
        assert!(ensemble_fired(
            Ratio::new(90, 100),
            49,
            100,
            Ratio::new(3, 1)
        ));
        assert!(ensemble_fired(
            Ratio::new(90, 100),
            50,
            100,
            Ratio::new(299, 100)
        ));

        assert!(!budgetcurve_fired(Ratio::new(30, 100), 50, 100));
        assert!(budgetcurve_fired(Ratio::new(29, 100), 50, 100));
        assert!(budgetcurve_fired(Ratio::new(30, 100), 51, 100));

        assert!(!freeperiod_fired(5, 25, 100));
        assert!(freeperiod_fired(6, 25, 100));
        assert!(freeperiod_fired(5, 26, 100));

        assert!(!skel_cell_fired(Ratio::new(90, 100), Ratio::new(75, 100)));
        assert!(skel_cell_fired(Ratio::new(89, 100), Ratio::new(75, 100)));
        assert!(skel_cell_fired(Ratio::new(90, 100), Ratio::new(74, 100)));
    }
}
