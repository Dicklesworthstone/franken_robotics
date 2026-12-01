//! Fallback ledger, group 4 (`N40-26`): the twenty-eight kill gates of mission queries and inverse design (Augur and
//! its synthesis lanes, §25.27), adversarial worlds (Nemesis, §26.15), counterfactual debugging (Autopsy, §27.17) and
//! the studio loop (Atelier, §28.23), and the two rows the group enters by `introduce` amendment (KILL-AUGUR-SOS,
//! §25.4, and KILL-AUGUR-FAMILYKERNEL, §25.12).
//!
//! [`SEEDS`] is the ledger text of the twenty-eight rows, byte for byte, as the plan's table compiled it; one row,
//! KILL-AUGUR-PROBE, carries a later trigger by a dated `trigger` amendment ([`PROBE_ADDED_TRIGGER`],
//! [`current_trigger`]). [`INTRODUCED`] is the text of the two `introduce` amendments, counted in none of the
//! twenty-eight. [`IDS_PATH`] is the `--live --ids` list of all thirty with the hash of each row's current text.
//! [`SCOPE_KINDS`] names the rows decided per scope.
//!
//! KILL-AUGUR-FALSECERT stands from M1: one certificate accepted by `frob-verify` and shown false within its scope
//! suspends its proof kind at once. [`FalseCertRecord`] is that procedure (§25.5.5) as data, with the check that a
//! kind with a confirmed false certificate is never left in service (RC-41). The trigger functions evaluate the
//! numeric triggers at the ledger's thresholds.
//!
//! Determinism class D0: pure functions over their inputs; prints nothing (rule L-7).

use frob_core::proof::ProofKind;

use super::LedgerSeed;
use crate::register::kill::{KillMode, KillOutcome, ScopeKind};

/// Repository-relative path of this group's `--live --ids` list (`<KILL-ID> <kill_row_seed_hash>`).
pub const IDS_PATH: &str = "crates/frob-conformance/tests/fixtures/kill_ledger/mind2.ids";

pub const KILL_AUGUR_CUTS: &str = "KILL-AUGUR-CUTS";
pub const KILL_AUGUR_FALSECERT: &str = "KILL-AUGUR-FALSECERT";
pub const KILL_AUGUR_PROBE: &str = "KILL-AUGUR-PROBE";
pub const KILL_AUGUR_REGION: &str = "KILL-AUGUR-REGION";
pub const KILL_AUGUR_REUSE: &str = "KILL-AUGUR-REUSE";
pub const KILL_AUGUR_TIE: &str = "KILL-AUGUR-TIE";
pub const KILL_RARE: &str = "KILL-RARE";
pub const KILL_MCW: &str = "KILL-MCW";
pub const KILL_RANK: &str = "KILL-RANK";
pub const KILL_AUGUR_SOS: &str = "KILL-AUGUR-SOS";
pub const KILL_AUGUR_FAMILYKERNEL: &str = "KILL-AUGUR-FAMILYKERNEL";
/// The proposed row of step 3 that waits for the owner's ruling and is not entered.
pub const KILL_SYNTH_PLACEMENT: &str = "KILL-SYNTH-PLACEMENT";

/// The twenty-eight seeded rows of the group (`N40-26` step 1), in ledger order.
pub const SEEDS: &[LedgerSeed] = &[
    LedgerSeed {
        id: "KILL-AUGUR-ALIAS",
        section: "25.27",
        consumers: &[],
        trigger: "Generated alias witnesses are contradicted by a permitted probe in more than 5% of audited cases",
        fallback: "Witnesses are labelled experiment-specific only; universal observability claims are refused",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["PILOT-ALIAS-01", "GATE-AUGUR-10"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-AUGUR-CUTS",
        section: "25.27",
        consumers: &[],
        trigger: "One false cut on the frozen catalog, or less than 70% of evaluation cost saved; or one quotient merge with different replayed traces",
        fallback: "Cuts off: exhaustive evaluation with the static screen as an ordering heuristic. Quotient off: memoize on full model identity only",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["PILOT-CUTS-01", "PILOT-QUOTIENT-01"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-AUGUR-DOMINANCE",
        section: "25.27",
        consumers: &[],
        trigger: "One mislabelled joint outcome, or a conventional reachability tool closes the same cells at similar cost",
        fallback: "Paired comparison by replay under the studies of §24; the product lowering is kept only as the rule for space-indexed shared inputs",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["PILOT-C-40", "GATE-AUGUR-16"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-AUGUR-FACILITY",
        section: "25.27",
        consumers: &[],
        trigger: "The acceptance fixture fails to discriminate two strategies, or misses a seeded failure after one repair cycle",
        fallback: "Single-robot missions with priced world edits from §19; multi-robot composition is parked",
        decided: "M8",
        mode: KillMode::Exit,
        reads: &["PILOT-FACILITY-01", "GATE-AUGUR-24"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-AUGUR-FALSECERT",
        section: "25.27",
        consumers: &[],
        trigger: "One certificate accepted by `frob-verify` is shown false within its scope",
        fallback: "The procedure of §25.5.5; if the cause is the rule and not an implementation defect, the proof kind is removed and its cells become `Tested`",
        decided: "M1",
        mode: KillMode::Standing,
        reads: &[
            "PILOT-CERT-01",
            "GATE-AUGUR-01",
            "GATE-AUGUR-05",
            "GATE-AUGUR-06",
        ],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-AUGUR-LABELS",
        section: "25.27",
        consumers: &[],
        trigger: "Deriving command sets costs more than labelling every part, or an inner set contains a failing command",
        fallback: "The query is kept for supplied sets through a conventional solver; extraction from contact is parked",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["PILOT-LABELSET-01", "PILOT-LABELS-01", "GATE-AUGUR-19"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-AUGUR-PHASE",
        section: "25.27",
        consumers: &[],
        trigger: "No proposed gait is admitted by a full rollout, or trajectory optimization finds every proposed gait at lower total cost",
        fallback: "A-09 remains a forward diagnostic; the inverse query and the atlas are parked",
        decided: "M6",
        mode: KillMode::Exit,
        reads: &["PILOT-PHASE-01", "PILOT-PHASE-02", "GATE-AUGUR-20"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-AUGUR-PROBE",
        section: "25.27",
        consumers: &[],
        trigger: "The generator never beats the programmed expert plus direct measurement at matched correctness on the coupled-layout experiment, or issues one false lower bound",
        fallback: "`experiment.suggest` ships the expert grid and the direct measurement; the experiment grammar is parked",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["PILOT-PROBE-01", "GATE-AUGUR-11", "GATE-AUGUR-34"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-AUGUR-REGION",
        section: "25.27",
        consumers: &[],
        trigger: "The pilot of §25.6 meets its falsifier (more than 90% undecided in the best arm, or more than 95% of decided volume from one monotone bound), or GATE-AUGUR-09 fails after one repair cycle",
        fallback: "Region certificates are removed; family answers use dual witnesses, monotone bounds and pointwise static analyses; untested regions are reported as sample coverage, `Estimated`",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["PILOT-C-32", "GATE-AUGUR-09"],
        reread: &["M4"],
    },
    LedgerSeed {
        id: "KILL-AUGUR-REUSE",
        section: "25.27",
        consumers: &[],
        trigger: "One incorrectly inherited verdict from an implication rule",
        fallback: "That rule is removed; reuse falls back to the dependency-keyed memo graph of §28",
        decided: "M3",
        mode: KillMode::Standing,
        reads: &["PILOT-REVALIDATE-01", "GATE-AUGUR-12"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-AUGUR-SEPARATE",
        section: "25.27",
        consumers: &[],
        trigger: "Minimization changes the failure mechanism in more than 20% of planted cases, or a conventional scenario tool with the same generator matches the result at equal cost",
        fallback: "Ship the Nemesis search and minimization without the design-pair query; keep counterexamples as regressions",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["PILOT-SEPARATE-01", "GATE-AUGUR-13"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-AUGUR-SYMEVENT",
        section: "25.27",
        consumers: &[],
        trigger: "The identity cannot separate the symmetric fixture from its mutations, or amortization shows no reduction in decision time on either GPU",
        fallback: "Per-event finite differences; symmetry is used only on smooth kernels",
        decided: "M6",
        mode: KillMode::Exit,
        reads: &["PILOT-SYMEVENT-01", "PILOT-SYMEVENT-02", "GATE-AUGUR-21"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-AUGUR-TIE",
        section: "25.27",
        consumers: &[],
        trigger: "On the strata of the M3 partial gate that use §25, a short robust program over a conventional solver reaches the same checked scope at comparable turnaround",
        fallback: "Ship that program behind the same verbs, schema and checker; retire any claim of exclusive expressivity on those families; spend the research budget on the first mission the program cannot resolve",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &[
            "PILOT-MISSION-01",
            "PILOT-INFOGAME-01",
            "GATE-AUGUR-02",
            "GATE-AUGUR-03",
            "GATE-AUGUR-04",
        ],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-AUGUR-TRANSPORT",
        section: "25.27",
        consumers: &[],
        trigger: "The interface arm needs as many target trials as the conditioned policy, or reports coverage where the referee shows a fall",
        fallback: "Family policies and inheritance of §23; the wrench-coverage test is kept as a static analysis",
        decided: "M8",
        mode: KillMode::Exit,
        reads: &["PILOT-TRANSPORT-01", "PILOT-TRANSPORT-02", "GATE-AUGUR-23"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SYNTH-CODESIGN",
        section: "25.27",
        consumers: &[],
        trigger: "The lane mis-ranks more than 20% of top designs against the referee, or prunes one independently feasible design",
        fallback: "Restrict to the closure analysis A-10 for actuator, battery and compute selection",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["PILOT-CODESIGN-01", "GATE-AUGUR-17"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SYNTH-CONT",
        section: "25.27",
        consumers: &[],
        trigger: "More than 0.1% lost paths, an unflagged lost path, or a missed known count",
        fallback: "The exact lane plus multi-start CPU recovery; every result labelled `Partial`",
        decided: "M8",
        mode: KillMode::Exit,
        reads: &["PILOT-C-34-cont", "GATE-AUGUR-22"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SYNTH-LINKAGE",
        section: "25.27",
        consumers: &[],
        trigger: "A certified linkage binds or changes circuit on the referee, or more than 25% of template instances exceed the caps",
        fallback: "Multi-start numerical optimization of linkage dimensions with the same circuit and clearance check, classed `Tested`",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["PILOT-C-34", "GATE-AUGUR-17"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SYNTH-TRAJOPT",
        section: "25.27",
        consumers: &[],
        trigger: "GATE-AUGUR-18 fails, or solves exceed the budget at 12 degrees of freedom",
        fallback: "Continuous optimization of §28 with the baseline controller in the inner loop",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["PILOT-TRAJOPT-01", "GATE-AUGUR-18"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-MCW",
        section: "26.15",
        consumers: &[],
        trigger: "On unplanted failures fewer than half of shrunk worlds have at most three edits, or fewer than 90% replay",
        fallback: "Nemesis ships full failing worlds with replay and single-edit contrasts ranked by margin; the format stays",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-NEMESIS-03"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-NEMESIS",
        section: "26.15",
        consumers: &[],
        trigger: "GATE-NEMESIS-02 fails after one repair cycle",
        fallback: "The search methods are removed; Nemesis keeps the legality profile, the oracle, the guard and shrinking, applied to failures that card randomization finds",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-NEMESIS-02"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-RARE",
        section: "26.15",
        consumers: &[],
        trigger: "In the exploration pilot the gain is below 10 times at 10⁻⁵, or the coverage of any interval offered as a bound is below 85%, or a planted mode is missed in more than 20% of repetitions",
        fallback: "Crude nominal sampling with the binomial bound alone; splitting is removed; tilting is kept only inside `nemesis.search`",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["PILOT-RARE-01", "GATE-NEMESIS-05"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-AUTOPSY",
        section: "27.17",
        consumers: &[],
        trigger: "GATE-AUTOPSY-03 fails after one repair cycle: planted-cause accuracy below 90%, or the top factor changes in more than 30% of cases at 10⁻⁷",
        fallback: "Single-factor paired re-runs from the episode start, with first-anomaly ordering labelled `Estimated`; coalitions and Shapley summaries are removed",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-AUTOPSY-03"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-ATLAS",
        section: "28.23",
        consumers: &[],
        trigger: "The A-26 pilot of §28.4 fails",
        fallback: "A-26 is a descriptive report with no validity label",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["PILOT-ATLAS-01"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-LADDER",
        section: "28.23",
        consumers: &[],
        trigger: "GATE-ATEL-08 fails after one repair cycle",
        fallback: "The fixed halving table is the allocation rule; the audit lane is kept as measurement",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-ATEL-08"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-RANK",
        section: "28.23",
        consumers: &["16.17"],
        trigger: "GATE-ATEL-07 fails for every morphology class tested",
        fallback: "R1 is `uninformative` everywhere and every candidate that survives static analysis is scored on the higher rung; the ladder's claim shrinks to stopping and elimination among trained candidates; §39 records the lost factor",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-ATEL-07"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-REUSE",
        section: "28.23",
        consumers: &[],
        trigger: "Any unsafe reuse in GATE-ATEL-11, or grade 3 saves less than a fifth of the recheck cost grade 2 leaves",
        fallback: "Grades 1 and 2 only",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-ATEL-11", "PILOT-REUSE-01"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-STATIC",
        section: "28.23",
        consumers: &[],
        trigger: "GATE-ATEL-01 fails (BET-05)",
        fallback: "`design check` verdicts are downgraded to advisory lints and the pruning claim is withdrawn",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-ATEL-01"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-VOI",
        section: "28.23",
        consumers: &[],
        trigger: "GATE-ATEL-15 fails",
        fallback: "Value of information is a stop rule only; `experiment.suggest` lists proposals unranked by value",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-ATEL-15"],
        reread: &[],
    },
];

/// The two rows entered by `introduce` amendments (`N40-26` step 3a), in amendment order.
pub const INTRODUCED: &[LedgerSeed] = &[
    LedgerSeed {
        id: "KILL-AUGUR-SOS",
        section: "25.4",
        consumers: &[],
        trigger: "F1, F2 or F3 of the pilot PILOT-SOS-01 holds (F1: a negative fixture yields a certificate that passes the exact check; F2: fewer than 6 of the 8 positive fixtures yield an exactly checked certificate at the stated degrees and caps; F3: the sum-of-squares certificate needs fewer checker operations than the best conventional certificate on fewer than 2 of the 8 positive fixtures); or, after funding, on the families run at M4 fewer than one cell in a hundred attempted is decided by the proposer and not by bisection within the same budget",
        fallback: "No sum-of-squares proposer; polynomial cells go to per-constraint paving with interval and Taylor enclosures",
        decided: "M4",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-SOS-01"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-AUGUR-FAMILYKERNEL",
        section: "25.12",
        consumers: &[],
        trigger: "The one-tenth rule fails on the registered workflow of the pilot PILOT-FAMILYKERNEL-01: the unremovable time u exceeds one tenth of the baseline's time, or the ceiling C₁ = 1/(1 − f + f/r + h) is below the ratio a family kernel would be claimed to deliver",
        fallback: "No specialized CUDA or Metal family solver for that workflow; the work moves to the stage that holds the time",
        decided: "M4",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-FAMILYKERNEL-01"],
        reread: &[],
    },
];

/// The trigger the subsection on shared nuisance parameters (§25.38) adds to KILL-AUGUR-PROBE by a dated amendment.
pub const PROBE_ADDED_TRIGGER: &str = "a certificate or a counterexample that depends on unshared values of a parameter declared shared passes the checker";

/// The rows of the group decided per scope: one entry per proof kind (KILL-AUGUR-FALSECERT), per half
/// (KILL-AUGUR-CUTS) and per stratum of the partial ten-fold gate (KILL-AUGUR-TIE; round-4 review note 2,
/// the entries of N25a-18).
pub const SCOPE_KINDS: &[(&str, ScopeKind)] = &[
    (KILL_AUGUR_CUTS, ScopeKind::Half),
    (KILL_AUGUR_FALSECERT, ScopeKind::Proofkind),
    (KILL_AUGUR_TIE, ScopeKind::Cell),
];

/// The current trigger of a seeded row: its seed, and for KILL-AUGUR-PROBE the clause its amendment adds.
#[must_use]
pub fn current_trigger(seed: &LedgerSeed) -> String {
    if seed.id == KILL_AUGUR_PROBE {
        format!("{}, or {PROBE_ADDED_TRIGGER}", seed.trigger)
    } else {
        seed.trigger.to_owned()
    }
}

/// The `scope_kind` a row of the group carries, if any.
#[must_use]
pub fn scope_kind(id: &str) -> Option<ScopeKind> {
    SCOPE_KINDS.iter().find(|(i, _)| *i == id).map(|(_, k)| *k)
}

// ---------------------------------------------------------------------------------------------------------------
// KILL-AUGUR-FALSECERT: the procedure of §25.5.5
// ---------------------------------------------------------------------------------------------------------------

/// The evidence class of a cell's verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellClass {
    Certified,
    Tested,
}

/// The cause the decision assigns to a false certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FalseCertCause {
    /// The proof rule is unsound: the kind is removed and its cells stay `Tested`.
    Rule,
    /// An implementation defect: fixed, the counterexample made a permanent negative control, the kind restored
    /// only after the mutation corpus passes again.
    Implementation,
}

/// Whether a proof kind may issue `Certified` cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProofKindState {
    InService,
    Suspended,
    Removed,
}

/// Why a false-certificate record is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FalseCertRefusal {
    /// RC-41: a proof kind with a confirmed false certificate left in service without the restoration conditions.
    KindLeftInService,
    /// A cell of a suspended or removed kind still reads `Certified`.
    CellStillCertified,
    /// The decision needs a cause, `rule` or `implementation`.
    CauseUndecided,
    /// A removed kind is removed for a rule fault only.
    RemovedWithoutRuleCause,
}

impl FalseCertRefusal {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::KindLeftInService => "falsecert-kind-in-service",
            Self::CellStillCertified => "falsecert-cell-certified",
            Self::CauseUndecided => "falsecert-cause-undecided",
            Self::RemovedWithoutRuleCause => "falsecert-removed-without-rule",
        }
    }
}

/// One confirmed false certificate and what the procedure did with its proof kind and cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FalseCertRecord {
    pub kind: ProofKind,
    pub state: ProofKindState,
    pub cause: Option<FalseCertCause>,
    pub counterexample_registered: bool,
    pub mutation_corpus_passed: bool,
    /// The cells the kind certified, with their class after the procedure.
    pub cells: Vec<(String, CellClass)>,
}

impl FalseCertRecord {
    /// A certificate of `kind` accepted by `frob-verify` is shown false: the kind is suspended at once and every
    /// cell it certified falls to `Tested`.
    #[must_use]
    pub fn on_false_certificate(kind: ProofKind, cells: &[&str]) -> Self {
        Self {
            kind,
            state: ProofKindState::Suspended,
            cause: None,
            counterexample_registered: false,
            mutation_corpus_passed: false,
            cells: cells
                .iter()
                .map(|c| ((*c).to_owned(), CellClass::Tested))
                .collect(),
        }
    }

    /// The decision's cause: a rule fault removes the kind; an implementation defect leaves it suspended until
    /// [`Self::restore`].
    pub fn decide(&mut self, cause: FalseCertCause) {
        self.cause = Some(cause);
        if cause == FalseCertCause::Rule {
            self.state = ProofKindState::Removed;
        }
    }

    /// Restore an implementation-defect kind once its counterexample is a negative control and the mutation
    /// corpus passes again. Its cells stay `Tested` until they are certified anew.
    pub fn restore(
        &mut self,
        counterexample_registered: bool,
        mutation_corpus_passed: bool,
    ) -> Result<(), FalseCertRefusal> {
        self.counterexample_registered = counterexample_registered;
        self.mutation_corpus_passed = mutation_corpus_passed;
        self.state = ProofKindState::InService;
        check_false_cert_record(self)
    }

    /// The scope of the kill-row decision entry for this kind (`proofkind:<kind>`).
    #[must_use]
    pub fn scope(&self) -> String {
        format!("{}:{}", ScopeKind::Proofkind.as_str(), self.kind.as_str())
    }

    /// The outcome of the kind's decision entry: a rule fault fires the row for that kind alone; a fixed
    /// implementation defect does not.
    pub fn outcome(&self) -> Result<KillOutcome, FalseCertRefusal> {
        match self.cause {
            Some(FalseCertCause::Rule) => Ok(KillOutcome::Fired),
            Some(FalseCertCause::Implementation) => Ok(KillOutcome::NotFired),
            None => Err(FalseCertRefusal::CauseUndecided),
        }
    }
}

/// The checks on a false-certificate record (RC-41 among them).
pub fn check_false_cert_record(r: &FalseCertRecord) -> Result<(), FalseCertRefusal> {
    if r.state != ProofKindState::InService
        && r.cells.iter().any(|(_, c)| *c == CellClass::Certified)
    {
        return Err(FalseCertRefusal::CellStillCertified);
    }
    match r.state {
        ProofKindState::InService => {
            let restorable = r.cause == Some(FalseCertCause::Implementation)
                && r.counterexample_registered
                && r.mutation_corpus_passed;
            if restorable {
                Ok(())
            } else {
                Err(FalseCertRefusal::KindLeftInService)
            }
        }
        ProofKindState::Removed if r.cause != Some(FalseCertCause::Rule) => {
            Err(FalseCertRefusal::RemovedWithoutRuleCause)
        }
        ProofKindState::Removed | ProofKindState::Suspended => Ok(()),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Numeric triggers, at the ledger's thresholds (integer arithmetic)
// ---------------------------------------------------------------------------------------------------------------

/// KILL-AUGUR-ALIAS: generated alias witnesses contradicted by a permitted probe in more than 5% of audited cases.
#[must_use]
pub const fn kill_augur_alias_fired(contradicted: u64, audited: u64) -> bool {
    audited > 0 && (contradicted as u128) * 20 > audited as u128
}

/// KILL-AUGUR-CUTS, half `cuts`: one false cut on the frozen catalog, or less than 70% of evaluation cost saved
/// (`cost_with_cuts` against `cost_exhaustive`).
#[must_use]
pub const fn kill_augur_cuts_half_fired(
    false_cuts: u64,
    cost_with_cuts: u64,
    cost_exhaustive: u64,
) -> bool {
    false_cuts >= 1
        || cost_with_cuts >= cost_exhaustive
        || ((cost_exhaustive - cost_with_cuts) as u128) * 10 < (cost_exhaustive as u128) * 7
}

/// KILL-AUGUR-CUTS, half `quotient`: one quotient merge of designs with different replayed traces.
#[must_use]
pub const fn kill_augur_quotient_half_fired(merges_with_different_traces: u64) -> bool {
    merges_with_different_traces >= 1
}

/// The falsifier of the region pilot of §25.6: more than 90% of the volume undecided in the best arm, or more than
/// 95% of the decided volume from one monotone bound (volumes in any common integer unit).
#[must_use]
pub const fn region_pilot_falsifier(
    undecided: u64,
    total: u64,
    largest_one_bound: u64,
    decided: u64,
) -> bool {
    (total > 0 && (undecided as u128) * 10 > (total as u128) * 9)
        || (decided > 0 && (largest_one_bound as u128) * 100 > (decided as u128) * 95)
}

/// KILL-AUGUR-SEPARATE (first clause): minimization changes the failure mechanism in more than 20% of planted cases.
#[must_use]
pub const fn kill_augur_separate_changed(changed: u64, planted: u64) -> bool {
    planted > 0 && (changed as u128) * 5 > planted as u128
}

/// KILL-SYNTH-CODESIGN: more than 20% of top designs mis-ranked against the referee, or one independently feasible
/// design pruned.
#[must_use]
pub const fn kill_synth_codesign_fired(misranked: u64, top: u64, feasible_pruned: u64) -> bool {
    feasible_pruned >= 1 || (top > 0 && (misranked as u128) * 5 > top as u128)
}

/// KILL-SYNTH-CONT: more than 0.1% lost paths, an unflagged lost path, or a missed known count.
#[must_use]
pub const fn kill_synth_cont_fired(
    lost: u64,
    paths: u64,
    unflagged: u64,
    known_count_missed: bool,
) -> bool {
    unflagged >= 1 || known_count_missed || (paths > 0 && (lost as u128) * 1_000 > paths as u128)
}

/// KILL-SYNTH-LINKAGE: a certified linkage binds or changes circuit on the referee, or more than 25% of template
/// instances exceed the caps.
#[must_use]
pub const fn kill_synth_linkage_fired(
    bound_or_changed: u64,
    over_caps: u64,
    instances: u64,
) -> bool {
    bound_or_changed >= 1 || (instances > 0 && (over_caps as u128) * 4 > instances as u128)
}

/// The degrees of freedom at which KILL-SYNTH-TRAJOPT reads the solve budget.
pub const TRAJOPT_DOF: u32 = 12;

/// KILL-SYNTH-TRAJOPT: GATE-AUGUR-18 fails, or solves exceed the budget at 12 degrees of freedom.
#[must_use]
pub const fn kill_synth_trajopt_fired(
    gate_18_failed: bool,
    dof: u32,
    solve_s: u64,
    budget_s: u64,
) -> bool {
    gate_18_failed || (dof >= TRAJOPT_DOF && solve_s > budget_s)
}

/// KILL-MCW: on unplanted failures fewer than half of shrunk worlds have at most three edits, or fewer than 90%
/// replay.
#[must_use]
pub const fn kill_mcw_fired(at_most_three_edits: u64, replayed: u64, shrunk: u64) -> bool {
    shrunk > 0
        && ((at_most_three_edits as u128) * 2 < shrunk as u128
            || (replayed as u128) * 10 < (shrunk as u128) * 9)
}

/// What KILL-RARE's three alternative triggers read from the exploration pilot at 10⁻⁵.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RareReading {
    /// Episodes crude sampling needs to reach the planted failure.
    pub crude_episodes: u64,
    /// Episodes the best exploration method needs (gain = crude / method).
    pub method_episodes: u64,
    /// Intervals offered as bounds that covered the truth, of those offered.
    pub intervals_covering: u64,
    pub intervals_offered: u64,
    /// Repetitions in which a planted mode was missed, of all repetitions.
    pub mode_missed: u64,
    pub repetitions: u64,
}

/// KILL-RARE: gain below 10 times at 10⁻⁵, or coverage of any interval offered as a bound below 85%, or a planted
/// mode missed in more than 20% of repetitions. Each clause decides alone.
#[must_use]
pub const fn kill_rare_fired(r: RareReading) -> bool {
    let gain_low = (r.crude_episodes as u128) < (r.method_episodes as u128) * 10;
    let coverage_low = r.intervals_offered > 0
        && (r.intervals_covering as u128) * 100 < (r.intervals_offered as u128) * 85;
    let mode_missed = r.repetitions > 0 && (r.mode_missed as u128) * 5 > r.repetitions as u128;
    gain_low || coverage_low || mode_missed
}

/// KILL-AUTOPSY: GATE-AUTOPSY-03 fails after one repair cycle: planted-cause accuracy below 90%, or the top factor
/// changes in more than 30% of cases at 10⁻⁷.
#[must_use]
pub const fn kill_autopsy_fired(
    correct: u64,
    failures: u64,
    top_changed: u64,
    repair_cycles: u32,
) -> bool {
    repair_cycles >= 1
        && failures > 0
        && ((correct as u128) * 10 < (failures as u128) * 9
            || (top_changed as u128) * 10 > (failures as u128) * 3)
}

/// KILL-REUSE: any unsafe reuse in GATE-ATEL-11, or grade 3 saves less than a fifth of the recheck cost grade 2
/// leaves.
#[must_use]
pub const fn kill_reuse_fired(
    unsafe_reuses: u64,
    grade3_saving: u64,
    grade2_residual: u64,
) -> bool {
    unsafe_reuses >= 1 || (grade3_saving as u128) * 5 < grade2_residual as u128
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::gates_v0::GateRegistry;
    use crate::register::kill::{
        KillDueContext, SeededKillRow, decisions_in_force, due_kill_gates, effective_fallback_text,
        format_introduce_inline_table, kill_row_seed_hash,
    };
    use crate::register::ledger::seeded_kill_rows;
    use crate::register::validate::{Register, ValidationContext, parse_and_validate_bytes};

    const RHEX: &str = "abababababababababababababababababababababababababababababababab";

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

    /// Reasons of the violations naming `id` when `text` loads under `ctx` (empty when it loads).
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

    /// One decision entry as a TOML inline table, its ADR at the canonical path.
    fn entry(
        id: &str,
        exit: &str,
        scope: Option<&str>,
        reading: Option<&str>,
        outcome: &str,
    ) -> String {
        let scope = scope
            .map(|s| format!("scope = \"{s}\", "))
            .unwrap_or_default();
        let (reading_kv, suffix) = reading.map_or((String::new(), String::new()), |r| {
            (format!("reading = \"{r}\", "), format!("-{r}"))
        });
        format!(
            "{{ exit = \"{exit}\", {scope}{reading_kv}outcome = \"{outcome}\", adr = \"docs/adr/ADR-{id}-{exit}{suffix}.md\", date = \"2027-02-01\", session = \"s-decide\", receipts = [\"{RHEX}\"] }}"
        )
    }

    /// `text` with a `decision` array of `entries` added at the end of the row `id`.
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

    /// `text` without the `[[amendment]]` record that names `gate` with `field`.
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

    #[test]
    fn twenty_eight_rows() {
        assert_eq!(SEEDS.len(), 28);
        assert_eq!(seeded_ids().len(), 28, "seed identifiers are unique");
        assert!(seeded_ids().is_disjoint(&introduced_ids()));
        let reg = committed();
        for s in SEEDS.iter().chain(INTRODUCED) {
            let rows: Vec<_> = reg.gates.iter().filter(|g| g.id == s.id).collect();
            assert_eq!(rows.len(), 1, "{} must be one row of the register", s.id);
            let g = rows[0];
            assert!(
                g.is_kill() && g.kill.mode_explicit,
                "{} is a kill record with its mode",
                s.id
            );
            assert!(g.kill.decisions.is_empty(), "{} is undecided", s.id);
            assert_eq!(g.kill.scope_kind, scope_kind(s.id), "{} scope_kind", s.id);
        }
        // AC2: the two standing rows; every other seeded row `exit`.
        for s in SEEDS {
            let want = match s.id {
                KILL_AUGUR_FALSECERT | KILL_AUGUR_REUSE => KillMode::Standing,
                _ => KillMode::Exit,
            };
            assert_eq!(reg.get(s.id).expect("row").kill.mode, want, "{} mode", s.id);
        }
        // AC3 with review note 2: proofkind, half and cell, on three rows only.
        assert_eq!(
            SEEDS
                .iter()
                .filter(|s| reg.get(s.id).expect("row").kill.scope_kind.is_some())
                .count(),
            3
        );
        // AC4: KILL-RANK is Atelier's, Kinesis its consumer, and its trigger is Atelier's.
        let rank = reg.get(KILL_RANK).expect("row");
        assert_eq!(
            (rank.section.as_str(), rank.consumers.as_slice()),
            ("28.23", &["16.17".to_owned()][..])
        );
        let t = rank.kill.trigger.as_deref().unwrap_or("");
        assert!(
            t.contains("GATE-ATEL-07") && !t.contains('τ'),
            "the Kinesis τ trigger is not the kill trigger"
        );
    }

    #[test]
    fn text_equals_seed() {
        let reg = committed();
        for s in SEEDS.iter().chain(INTRODUCED) {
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
            assert_eq!(g.section, s.section, "{} owner section", s.id);
            assert_eq!(g.consumers, s.consumers, "{} consumers", s.id);
        }
        // KILL-AUGUR-PROBE's added trigger is its one dated amendment, from the seeded text.
        let probe: Vec<_> = reg
            .amendments
            .iter()
            .filter(|a| a.gate == KILL_AUGUR_PROBE)
            .collect();
        assert_eq!(probe.len(), 1);
        assert_eq!(probe[0].field.as_str(), "trigger");
        assert_eq!(probe[0].old, seed(KILL_AUGUR_PROBE).trigger);
        assert_eq!(probe[0].new, current_trigger(seed(KILL_AUGUR_PROBE)));
        // The `--live --ids` list: the twenty-eight, then the two introduced, each with the hash of its current text.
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
        for s in SEEDS
            .iter()
            .filter(|s| s.id != KILL_AUGUR_PROBE)
            .chain(INTRODUCED)
        {
            assert_eq!(
                kill_row_seed_hash(&current_trigger(s), s.fallback),
                s.seed_hash(),
                "{}",
                s.id
            );
        }
        // Replay from the seeds (PROBE through its amendment, the introduced rows from theirs) is clean.
        let ctx = seeded_ctx(&reg, &[]);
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
        let anchor = "coalitions and Shapley summaries are removed";
        assert_eq!(text.matches(anchor).count(), 1);
        let edited = text.replacen(anchor, "coalitions and Shapley summaries are removes", 1);
        let errs = parse_and_validate_bytes(edited.as_bytes(), "rc11.toml", &ctx)
            .expect_err("edit caught");
        assert!(
            errs.iter()
                .any(|v| v.gate_id.as_deref() == Some("KILL-AUTOPSY")
                    && v.field.as_deref() == Some("fallback")),
            "a hand edit of KILL-AUTOPSY's fallback must name the row and field: {errs:?}"
        );
    }

    #[test]
    fn decided_by_exit() {
        // Step 2: standing from M1 1, M3 11, M4 11, M6 2, M8 3.
        let mut by_decided = [0usize; 9];
        for s in SEEDS {
            by_decided[s.decided[1..].parse::<usize>().expect("milestone")] += 1;
        }
        assert_eq!(by_decided, [0, 1, 0, 11, 11, 0, 2, 0, 3]);
        // The due sets add the standing rows at every later exit and KILL-AUGUR-REGION's re-reading at M4.
        let reg = committed();
        let counts: Vec<usize> = (0..=8)
            .map(|m| {
                due_kill_gates(&reg, &format!("M{m}"), &KillDueContext::default())
                    .iter()
                    .filter(|i| seeded_ids().contains(i.gate_id.as_str()))
                    .count()
            })
            .collect();
        assert_eq!(counts, vec![0, 1, 1, 12, 14, 2, 4, 2, 5]);
    }

    #[test]
    fn falsecert_standing_from_m1() {
        let reg = committed();
        let due_exits = |id: &str| -> Vec<usize> {
            (0..=8)
                .filter(|m| {
                    due_kill_gates(&reg, &format!("M{m}"), &KillDueContext::default())
                        .iter()
                        .any(|i| i.gate_id == id)
                })
                .collect()
        };
        assert_eq!(due_exits(KILL_AUGUR_FALSECERT), (1..=8).collect::<Vec<_>>());
        assert_eq!(due_exits(KILL_AUGUR_REUSE), (3..=8).collect::<Vec<_>>());
    }

    /// RC-41: a false certificate found and the proof kind left in service is refused.
    #[test]
    fn falsecert_procedure() {
        let mut r =
            FalseCertRecord::on_false_certificate(ProofKind::LpFarkas, &["c-01", "c-02", "c-03"]);
        assert_eq!(r.state, ProofKindState::Suspended);
        assert!(
            r.cells.iter().all(|(_, c)| *c == CellClass::Tested),
            "its three cells become Tested"
        );
        assert_eq!(r.cells.len(), 3);
        assert_eq!(check_false_cert_record(&r), Ok(()));
        assert_eq!(
            r.outcome(),
            Err(FalseCertRefusal::CauseUndecided),
            "the decision demands a cause"
        );
        assert_eq!(r.scope(), "proofkind:lp-farkas");
        // The planted defect: the kind left in service with no cause, or before the corpus passes.
        let mut left = r.clone();
        left.state = ProofKindState::InService;
        assert_eq!(
            check_false_cert_record(&left),
            Err(FalseCertRefusal::KindLeftInService)
        );
        let mut certified = r.clone();
        certified.cells[1].1 = CellClass::Certified;
        assert_eq!(
            check_false_cert_record(&certified),
            Err(FalseCertRefusal::CellStillCertified)
        );
        // Implementation defect: restored only with the negative control and a passing corpus.
        let mut fixed = r.clone();
        fixed.decide(FalseCertCause::Implementation);
        assert_eq!(fixed.state, ProofKindState::Suspended);
        assert_eq!(fixed.outcome(), Ok(KillOutcome::NotFired));
        assert_eq!(
            fixed.clone().restore(true, false),
            Err(FalseCertRefusal::KindLeftInService)
        );
        assert_eq!(
            fixed.clone().restore(false, true),
            Err(FalseCertRefusal::KindLeftInService)
        );
        assert_eq!(fixed.restore(true, true), Ok(()));
        // Rule fault: removed for good, the row fired for this kind.
        r.decide(FalseCertCause::Rule);
        assert_eq!(
            (r.state, r.outcome()),
            (ProofKindState::Removed, Ok(KillOutcome::Fired))
        );
        assert_eq!(check_false_cert_record(&r), Ok(()));
        assert_eq!(
            r.clone().restore(true, true),
            Err(FalseCertRefusal::KindLeftInService)
        );
        let mut removed_wrongly = r;
        removed_wrongly.cause = Some(FalseCertCause::Implementation);
        assert_eq!(
            check_false_cert_record(&removed_wrongly),
            Err(FalseCertRefusal::RemovedWithoutRuleCause)
        );
    }

    #[test]
    fn falsecert_per_kind() {
        let text = gates_text();
        let ctx = ValidationContext::default();
        let id = KILL_AUGUR_FALSECERT;
        let lp = entry(id, "M1", Some("proofkind:lp-farkas"), None, "fired");
        let sos = entry(id, "M1", Some("proofkind:sos-gram"), None, "not-fired");
        let reg = load(&with_decisions(&text, id, &[lp.clone(), sos.clone()]), &ctx)
            .expect("per-kind entries load");
        let row = reg.get(id).expect("row");
        let force = decisions_in_force(row, &reg);
        assert_eq!(
            force[&Some("proofkind:lp-farkas".to_owned())].outcome,
            KillOutcome::Fired
        );
        assert_eq!(
            force[&Some("proofkind:sos-gram".to_owned())].outcome,
            KillOutcome::NotFired
        );
        assert_eq!(
            effective_fallback_text(row, force[&Some("proofkind:lp-farkas".to_owned())]),
            seed(id).fallback,
            "the fallback is in force for lp-farkas only"
        );
        // A second lp-farkas entry at that exit loads as `reopened`, and without it is a duplicate.
        let reopened = entry(
            id,
            "M1",
            Some("proofkind:lp-farkas"),
            Some("reopened"),
            "fired",
        );
        assert!(
            load(
                &with_decisions(&text, id, &[lp.clone(), sos.clone(), reopened]),
                &ctx
            )
            .is_ok()
        );
        let dup =
            load(&with_decisions(&text, id, &[lp.clone(), sos, lp]), &ctx).expect_err("duplicate");
        assert!(
            dup.iter()
                .any(|e| e.starts_with("decision-entry-duplicate")),
            "{dup:?}"
        );
        // An unscoped entry on the per-kind row is refused.
        let bare = load(
            &with_decisions(&text, id, &[entry(id, "M1", None, None, "fired")]),
            &ctx,
        )
        .expect_err("unscoped");
        assert!(
            bare.iter().any(|e| e.starts_with("decision-scope-invalid")),
            "{bare:?}"
        );
    }

    #[test]
    fn cuts_two_halves() {
        let text = gates_text();
        let ctx = ValidationContext::default();
        let id = KILL_AUGUR_CUTS;
        // One false cut: the cuts half fires, the quotient half does not.
        assert!(kill_augur_cuts_half_fired(1, 100, 1_000));
        assert!(!kill_augur_quotient_half_fired(0));
        let cuts = entry(id, "M4", Some("half:cuts"), None, "fired");
        let quotient = entry(id, "M4", Some("half:quotient"), None, "not-fired");
        let reg = load(&with_decisions(&text, id, &[cuts.clone(), quotient]), &ctx)
            .expect("two halves load");
        let force = decisions_in_force(reg.get(id).expect("row"), &reg);
        assert_eq!(
            force[&Some("half:cuts".to_owned())].outcome,
            KillOutcome::Fired
        );
        assert_eq!(
            force[&Some("half:quotient".to_owned())].outcome,
            KillOutcome::NotFired
        );
        // The same entry on a copy of the row without `scope_kind` is refused.
        let at = text.find("id = \"KILL-AUGUR-CUTS\"\n").expect("row");
        let sk = text[at..]
            .find("scope_kind = \"half\"\n")
            .expect("scope_kind")
            + at;
        let bare = format!(
            "{}{}",
            &text[..sk],
            &text[sk + "scope_kind = \"half\"\n".len()..]
        );
        let errs =
            load(&with_decisions(&bare, id, &[cuts]), &ctx).expect_err("scope without scope_kind");
        assert!(
            errs.iter().any(|e| e.starts_with("decision-scope-invalid")),
            "{errs:?}"
        );
        // Thresholds: 70% saved stays, 69% fires.
        assert!(!kill_augur_cuts_half_fired(0, 300, 1_000));
        assert!(kill_augur_cuts_half_fired(0, 310, 1_000));
        assert!(kill_augur_quotient_half_fired(1));
    }

    #[test]
    fn region_reread_m4() {
        let reg = committed();
        let region = reg.get(KILL_AUGUR_REGION).expect("row");
        assert_eq!(region.kill.decided.as_deref(), Some("M3"));
        assert_eq!(region.kill.reread, ["M4"]);
        let due_at = |r: &Register, m: &str| {
            due_kill_gates(r, m, &KillDueContext::default())
                .iter()
                .any(|i| i.gate_id == KILL_AUGUR_REGION)
        };
        assert!(due_at(&reg, "M3") && due_at(&reg, "M4") && !due_at(&reg, "M5"));
        // The M3 entry reads the pilot, the M4 entry the gate; both load.
        let text = gates_text();
        let both = [
            entry(KILL_AUGUR_REGION, "M3", None, None, "not-fired"),
            entry(KILL_AUGUR_REGION, "M4", None, None, "not-fired"),
        ];
        assert!(
            load(
                &with_decisions(&text, KILL_AUGUR_REGION, &both),
                &ValidationContext::default()
            )
            .is_ok()
        );
        // Without `reread` the M4 exit asks for nothing.
        let mut copy = reg.clone();
        copy.gates
            .iter_mut()
            .find(|g| g.id == KILL_AUGUR_REGION)
            .expect("row")
            .kill
            .reread
            .clear();
        assert!(due_at(&copy, "M3") && !due_at(&copy, "M4"));
        // The pilot's falsifier at its thresholds.
        assert!(!region_pilot_falsifier(90, 100, 95, 100));
        assert!(region_pilot_falsifier(91, 100, 0, 9));
        assert!(region_pilot_falsifier(10, 100, 96, 100));
    }

    /// AC6: the two rows load from their `introduce` amendments; each without it is refused; an amendment dated
    /// after a receipt of its pilot is refused; a pilot naming either is no longer `to-register`.
    #[test]
    fn introduced_rows() {
        let reg = committed();
        assert_eq!(
            SEEDS.len(),
            28,
            "the introduced rows leave the seeded count at twenty-eight"
        );
        for (s, pilot) in INTRODUCED
            .iter()
            .zip(["PILOT-SOS-01", "PILOT-FAMILYKERNEL-01"])
        {
            let g = reg.get(s.id).expect("row");
            assert_eq!(
                (g.kill.mode, g.kill.decided.as_deref()),
                (KillMode::PilotBeforeFunding, Some("M4"))
            );
            assert_eq!(g.kill.reads, [pilot]);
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

            let unseeded = [s.id];
            let ctx = seeded_ctx(&reg, &unseeded);
            let text = gates_text();
            assert!(
                reasons_for(&text, &ctx, s.id).is_empty(),
                "{} loads from its amendment",
                s.id
            );
            let without = without_amendment(&text, s.id, "introduce");
            assert!(
                reasons_for(&without, &ctx, s.id)
                    .iter()
                    .any(|r| r == "changed-without-amendment"),
                "{} with no amendment must be refused",
                s.id
            );
            let date = amds[0].date.clone();
            let mut late = ctx.clone();
            late.kill
                .gate_earliest_receipt_ts
                .insert(pilot.to_owned(), "2026-11-30T00:00:00Z".to_owned());
            assert!(date.as_str() > "2026-11-30T00:00:00Z");
            assert!(
                reasons_for(&text, &late, s.id)
                    .iter()
                    .any(|r| r == "amended-after-measurement"),
                "{} introduced after its pilot's receipt must be refused",
                s.id
            );
            let mut early = ctx;
            early
                .kill
                .gate_earliest_receipt_ts
                .insert(pilot.to_owned(), "2099-01-01T00:00:00Z".to_owned());
            assert!(reasons_for(&text, &early, s.id).is_empty());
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

    #[test]
    fn nemesis_reads() {
        let reg = committed();
        let rare = reg.get(KILL_RARE).expect("row");
        assert_eq!(rare.kill.reads, ["PILOT-RARE-01", "GATE-NEMESIS-05"]);
        let mcw = reg.get(KILL_MCW).expect("row");
        assert_eq!(mcw.kill.reads, ["GATE-NEMESIS-03"]);
        for g in [rare, mcw] {
            assert_eq!(
                (g.kill.mode, g.kill.decided.as_deref()),
                (KillMode::Exit, Some("M3")),
                "{}",
                g.id
            );
        }
    }

    #[test]
    fn placement_not_entered() {
        assert!(committed().get(KILL_SYNTH_PLACEMENT).is_none());
        assert!(
            !SEEDS
                .iter()
                .chain(INTRODUCED)
                .any(|s| s.id == KILL_SYNTH_PLACEMENT)
        );
        assert!(!gates_text().contains(KILL_SYNTH_PLACEMENT));
    }

    #[test]
    fn rare_three_triggers() {
        let base = RareReading {
            crude_episodes: 1_200,
            method_episodes: 100,
            intervals_covering: 90,
            intervals_offered: 100,
            mode_missed: 1,
            repetitions: 10,
        };
        assert!(
            !kill_rare_fired(base),
            "gain 12, coverage 0.9, 10% missed: not fired"
        );
        assert!(
            kill_rare_fired(RareReading {
                crude_episodes: 800,
                ..base
            }),
            "gain 8"
        );
        assert!(
            kill_rare_fired(RareReading {
                intervals_covering: 83,
                ..base
            }),
            "coverage 0.83"
        );
        assert!(
            kill_rare_fired(RareReading {
                mode_missed: 25,
                repetitions: 100,
                ..base
            }),
            "25% missed"
        );
        assert!(!kill_rare_fired(RareReading {
            crude_episodes: 1_000,
            intervals_covering: 85,
            mode_missed: 2,
            ..base
        }));
    }

    #[test]
    fn reuse_grades() {
        assert!(
            kill_reuse_fired(0, 15, 100),
            "grade 3 saving 15% of the residual"
        );
        assert!(!kill_reuse_fired(0, 25, 100));
        assert!(
            !kill_reuse_fired(0, 20, 100),
            "a fifth is not less than a fifth"
        );
        assert!(kill_reuse_fired(1, 90, 100), "any unsafe reuse");
    }

    /// The thresholds of the known answers, on both sides.
    #[test]
    fn thresholds_known_answers() {
        assert!(!kill_augur_alias_fired(5, 100) && kill_augur_alias_fired(6, 100));
        assert!(!kill_augur_separate_changed(20, 100) && kill_augur_separate_changed(21, 100));
        assert!(!kill_synth_codesign_fired(20, 100, 0) && kill_synth_codesign_fired(21, 100, 0));
        assert!(kill_synth_codesign_fired(0, 100, 1));
        assert!(
            !kill_synth_cont_fired(1, 1_000, 0, false) && kill_synth_cont_fired(2, 1_000, 0, false)
        );
        assert!(
            kill_synth_cont_fired(0, 1_000, 1, false) && kill_synth_cont_fired(0, 1_000, 0, true)
        );
        assert!(!kill_synth_linkage_fired(0, 60, 240) && kill_synth_linkage_fired(0, 61, 240));
        assert!(kill_synth_linkage_fired(1, 0, 240));
        assert!(
            !kill_synth_trajopt_fired(false, 11, 900, 600),
            "the budget is read at 12 degrees of freedom"
        );
        assert!(
            kill_synth_trajopt_fired(false, 12, 601, 600)
                && !kill_synth_trajopt_fired(false, 12, 600, 600)
        );
        assert!(
            !kill_mcw_fired(50, 90, 100)
                && kill_mcw_fired(49, 100, 100)
                && kill_mcw_fired(100, 89, 100)
        );
        assert!(!kill_autopsy_fired(90, 100, 30, 1) && kill_autopsy_fired(89, 100, 0, 1));
        assert!(kill_autopsy_fired(100, 100, 31, 1) && !kill_autopsy_fired(0, 100, 100, 0));
        let text = |id: &str| current_trigger(seed(id));
        for (id, words) in [
            ("KILL-AUGUR-ALIAS", &["more than 5%"][..]),
            (KILL_AUGUR_CUTS, &["less than 70%"][..]),
            (KILL_AUGUR_REGION, &["more than 90%", "more than 95%"][..]),
            ("KILL-AUGUR-SEPARATE", &["more than 20%"][..]),
            ("KILL-SYNTH-CODESIGN", &["more than 20%"][..]),
            ("KILL-SYNTH-CONT", &["More than 0.1%"][..]),
            ("KILL-SYNTH-LINKAGE", &["more than 25%"][..]),
            ("KILL-SYNTH-TRAJOPT", &["12 degrees of freedom"][..]),
            (KILL_MCW, &["at most three edits", "fewer than 90%"][..]),
            (
                KILL_RARE,
                &["below 10 times", "below 85%", "more than 20%"][..],
            ),
            ("KILL-AUTOPSY", &["below 90%", "more than 30%"][..]),
            ("KILL-REUSE", &["less than a fifth"][..]),
        ] {
            for w in words {
                assert!(text(id).contains(w), "{id} states {w}");
            }
        }
    }

    /// RC-10: KILL-RARE's trigger lowered by an amendment dated after GATE-NEMESIS-05's first receipt is refused
    /// naming the row; KILL-AUGUR-PROBE's added clause dated after a receipt of a gate it reads is refused alike.
    #[test]
    fn trigger_lowered_after_receipt() {
        let text = gates_text();
        let reg = committed();
        let old = seed(KILL_RARE).trigger;
        let lowered = old.replacen("below 10 times", "below 5 times", 1);
        assert_ne!(lowered, old);
        let live = format!("trigger = \"{old}\"");
        assert_eq!(text.matches(&live).count(), 1);
        let planted = |date: &str| {
            format!(
                "{}\n[[amendment]]\nid = \"AMD-9026\"\ngate = \"{KILL_RARE}\"\nfield = \"trigger\"\nold = \"{old}\"\nnew = \"{lowered}\"\nreason = \"gain threshold lowered\"\ndate = \"{date}\"\ncommit = \"2626262626262626262626262626262626262626\"\n",
                text.replacen(&live, &format!("trigger = \"{lowered}\""), 1)
            )
        };
        let mut ctx = seeded_ctx(&reg, &[]);
        ctx.kill.gate_earliest_receipt_ts.insert(
            "GATE-NEMESIS-05".to_owned(),
            "2028-03-01T12:00:00Z".to_owned(),
        );
        let late = reasons_for(&planted("2028-03-01T13:00:00Z"), &ctx, KILL_RARE);
        assert!(
            late.iter().any(|r| r == "amended-after-measurement"),
            "{late:?}"
        );
        assert!(reasons_for(&planted("2028-03-01T11:00:00Z"), &ctx, KILL_RARE).is_empty());

        let mut probe_ctx = seeded_ctx(&reg, &[]);
        probe_ctx.kill.gate_earliest_receipt_ts.insert(
            "GATE-AUGUR-11".to_owned(),
            "2026-11-30T00:00:00Z".to_owned(),
        );
        assert!(
            reasons_for(&text, &probe_ctx, KILL_AUGUR_PROBE)
                .iter()
                .any(|r| r == "amended-after-measurement"),
            "the added clause must be dated before any measurement of the gate"
        );
        assert!(reasons_for(&text, &seeded_ctx(&reg, &[]), KILL_AUGUR_PROBE).is_empty());
    }
}
