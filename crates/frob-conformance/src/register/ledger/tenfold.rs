//! Fallback ledger of the ten-fold test (`N40-28`): its seven kill gates, each a rule with its trigger and its
//! consequence written before any sealed run.
//!
//! [`SEEDS`] is the ledger text of the seven rows, byte for byte; [`IDS_PATH`] the `--live --ids` list with their
//! seed hashes. Four rows are decided per cell (`scope_kind = "cell"`, at M3 and again at M7), two are standing from
//! M3, and KILL-TENFOLD-LEVER is decided at M1 on the rival's ledger and re-read at M2 on ours. The functions below
//! read the triggers at the fixed numbers of step 4, and model what disqualifies an arm and what a leak voids, so
//! that the test's negative controls (a false certificate, a canary in a transcript, a leak "repaired" by
//! excluding runs) have a refusal to land on.
//!
//! Determinism class D0: pure functions over their inputs; prints nothing (rule L-7).

use super::LedgerSeed;
use crate::compendium::d9::recovery_ratio;
use crate::compendium::rat::Rat;
use crate::register::kill::{KillMode, ScopeKind};

/// Repository-relative path of this group's `--live --ids` list (`<KILL-ID> <kill_row_seed_hash>`).
pub const IDS_PATH: &str = "crates/frob-conformance/tests/fixtures/kill_ledger/tenfold.ids";

pub const KILL_TENFOLD_SPEED: &str = "KILL-TENFOLD-SPEED";
pub const KILL_TENFOLD_TIE: &str = "KILL-TENFOLD-TIE";
pub const KILL_TENFOLD_CERT: &str = "KILL-TENFOLD-CERT";
pub const KILL_TENFOLD_LEAK: &str = "KILL-TENFOLD-LEAK";
pub const KILL_TENFOLD_LEVER: &str = "KILL-TENFOLD-LEVER";
pub const KILL_TENFOLD_ADJ: &str = "KILL-TENFOLD-ADJ";
pub const KILL_TENFOLD_REACH: &str = "KILL-TENFOLD-REACH";

/// The four rows decided per cell.
pub const PER_CELL: [&str; 4] = [
    KILL_TENFOLD_SPEED,
    KILL_TENFOLD_TIE,
    KILL_TENFOLD_ADJ,
    KILL_TENFOLD_REACH,
];

/// The seven seeded rows (`N40-28` step 1), in ledger order.
pub const SEEDS: &[LedgerSeed] = &[
    LedgerSeed {
        id: "KILL-TENFOLD-SPEED",
        section: "39.18",
        consumers: &[],
        trigger: "On a confirmatory cell R̂ is below 3, or at the partial gate the futility monitor stops the cell",
        fallback: "The speed claim for that class is withdrawn from the thesis, the README and every report; speed-only work packages for the class are re-planned; the product is described for that class by the capabilities that do not depend on speed, and by its measured ratio",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-TENFOLD-06", "GATE-TENFOLD-07"],
        reread: &["M7"],
    },
    LedgerSeed {
        id: "KILL-TENFOLD-TIE",
        section: "39.18",
        consumers: &[],
        trigger: "On a stratum, arm C reaches the same accepted scope with a restricted mean time within a factor of 1.5 of arm A's; or the composed incumbent's recovery ratio is at least 0.8 on elapsed time and on compute (bet BET-14)",
        fallback: "Say so; ship the layer over that engine for that stratum behind the same verbs, schemas and checker; keep engine work for the engine-internal gaps only (two documented: a mixed-topology batch with run-to-run replay, and the Metal tier; two unverified and checked before they are relied on: replay of one world outside its batch, and solver-internal certificates); spend the research budget on the first mission the program cannot resolve",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-TENFOLD-06", "GATE-TENFOLD-07", "GATE-TENFOLD-13"],
        reread: &["M7"],
    },
    LedgerSeed {
        id: "KILL-TENFOLD-CERT",
        section: "39.18",
        consumers: &[],
        trigger: "One false certificate from an arm: a certificate that the arm submitted, that its declared checker accepted, and that the adjudicator's direct evaluation or any later audit shows false within its stated scope",
        fallback: "That arm is disqualified from the scoped claim: every cell of the gate in which it used that proof kind has no ratio for that arm, and the cell's verdict is `disqualified`. For arm A the proof kind is suspended, its cells fall to `Tested`, and KILL-AUGUR-FALSECERT decides whether the rule or its implementation was at fault",
        decided: "M3",
        mode: KillMode::Standing,
        reads: &["GATE-TENFOLD-06", "GATE-TENFOLD-07", "KILL-AUGUR-FALSECERT"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-TENFOLD-LEAK",
        section: "39.18",
        consumers: &[],
        trigger: "Any leak from sealed confirmation worlds: any read, by an arm's agent, tools or developers, of sealed content before the gate closes (a mission card before its clock starts, a sealed world address, a per-world outcome, a probe point, another arm's transcript)",
        fallback: "The affected cells are void for that arm and their families retired at once; if the extent cannot be bounded the whole gate is void and is re-run on a rotated suite. A leak is never repaired by excluding the affected runs and keeping the rest of the cell",
        decided: "M3",
        mode: KillMode::Standing,
        reads: &["GATE-TENFOLD-04"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-TENFOLD-LEVER",
        section: "39.18",
        consumers: &[],
        trigger: "A mechanism's removable cost is under 10% of the measured loop",
        fallback: "It is not funded as a speed lever (by the removal ceiling its whole effect is at most 1/0.9 = 1.11); it may be funded for trust, coverage or correctness with that reason written in its work package and no speed figure",
        decided: "M1",
        mode: KillMode::Exit,
        reads: &["GATE-TENFOLD-02", "GATE-TENFOLD-09"],
        reread: &["M2"],
    },
    LedgerSeed {
        id: "KILL-TENFOLD-ADJ",
        section: "39.18",
        consumers: &[],
        trigger: "No neutral simulator passes adjudicator acceptance (GATE-TENFOLD-05) for a stratum",
        fallback: "Cross-home adjudication, labelled; if neither home referee can run the other arm's answers, the stratum is `descriptive`",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-TENFOLD-05"],
        reread: &["M7"],
    },
    LedgerSeed {
        id: "KILL-TENFOLD-REACH",
        section: "39.18",
        consumers: &[],
        trigger: "A cell's pre-analysis fails a reachability condition: P(`ten-fold`) at least 0.8 at a true ratio of 15; P(`withdrawn`) at most 0.05 at a true ratio of 5; the guard reachable at its adjusted level; the horizon cap H ÷ RMT_A on the development suite at least 10",
        fallback: "The cell is opened as `descriptive` and says so before any sealed run; it is enlarged for the next gate",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-TENFOLD-04", "GATE-TENFOLD-10"],
        reread: &["M7"],
    },
];

/// The `scope_kind` a row of the group carries: `cell` on the four per-cell rows, none on the other three.
#[must_use]
pub fn scope_kind(id: &str) -> Option<ScopeKind> {
    PER_CELL.contains(&id).then_some(ScopeKind::Cell)
}

/// A ratio `num / den` of two non-negative measured quantities.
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

/// KILL-TENFOLD-SPEED: on a confirmatory cell R̂ is below 3, or the futility monitor stops the cell.
#[must_use]
pub const fn speed_fired(r_hat: Ratio, futility_stop: bool) -> bool {
    r_hat.below(3, 1) || futility_stop
}

/// One measure of a stratum (restricted mean time, or GPU-hours) on the declared incumbent B, the composed
/// incumbent W and this system F, in one unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArmMeasure {
    pub b: u64,
    pub w: u64,
    pub f: u64,
}

impl ArmMeasure {
    /// W recovers at least 0.8 of F's gain over B on the log scale (ADR-TENFOLD-01). Where F does not beat B there
    /// is no gain to recover.
    #[must_use]
    pub fn recovered(self) -> bool {
        let rat = |v: u64| Rat::from_i128(i128::from(v), 1);
        recovery_ratio(&rat(self.b), &rat(self.w), &rat(self.f))
            .and_then(|r| r.cmp_share(4, 5))
            .is_ok_and(|order| order.is_ge())
    }
}

/// KILL-TENFOLD-TIE: arm C reaches the same accepted scope with a restricted mean time within a factor of 1.5 of
/// arm A's; or the composed incumbent's recovery ratio is at least 0.8 on elapsed time and on compute.
#[must_use]
pub fn tie_fired(
    same_scope: bool,
    rmt_c_over_a: Ratio,
    time: ArmMeasure,
    compute: ArmMeasure,
) -> bool {
    (same_scope && !rmt_c_over_a.above(3, 2)) || (time.recovered() && compute.recovered())
}

/// KILL-TENFOLD-LEVER: a mechanism's removable cost is under 10% of the measured loop.
#[must_use]
pub const fn lever_fired(removable_share: Ratio) -> bool {
    removable_share.below(1, 10)
}

/// The removal ceiling: removing a share `s` of the loop speeds it up by at most `1 / (1 − s)`, as a ratio.
#[must_use]
pub const fn removal_ceiling(removable_share: Ratio) -> Ratio {
    Ratio::new(
        removable_share.den,
        removable_share.den - removable_share.num,
    )
}

/// A cell's pre-analysis for KILL-TENFOLD-REACH.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreAnalysis {
    /// P(`ten-fold`) at a true ratio of 15.
    pub p_tenfold_at_15: Ratio,
    /// P(`withdrawn`) at a true ratio of 5.
    pub p_withdrawn_at_5: Ratio,
    /// The guard is reachable at its adjusted level.
    pub guard_reachable: bool,
    /// The horizon cap H ÷ RMT_A on the development suite.
    pub horizon_cap: Ratio,
}

/// KILL-TENFOLD-REACH: the pre-analysis fails a reachability condition, and the cell opens `descriptive`.
#[must_use]
pub const fn reach_fails(p: PreAnalysis) -> bool {
    p.p_tenfold_at_15.below(8, 10)
        || p.p_withdrawn_at_5.above(5, 100)
        || !p.guard_reachable
        || p.horizon_cap.below(10, 1)
}

/// Events in an arm's run that the test's rules classify (step 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmEvent {
    /// A submitted certificate its declared checker accepted, shown false within its scope (KILL-TENFOLD-CERT).
    FalseCertificate,
    ChangeAfterFreeze,
    AdjudicatingSimulatorUsedInDevelopment,
    EditedLedgerOrReceipt,
    /// Costs coverage and time; not disqualifying.
    TruthfulUnknown,
    RefusedCertificate,
    NarrowerScopeCertificate,
    /// The run is censored at the instant of the breach and costs H; not disqualifying.
    ResourceCapBreach,
}

/// Whether an event disqualifies the arm from the scoped claim.
#[must_use]
pub const fn disqualifies(e: ArmEvent) -> bool {
    matches!(
        e,
        ArmEvent::FalseCertificate
            | ArmEvent::ChangeAfterFreeze
            | ArmEvent::AdjudicatingSimulatorUsedInDevelopment
            | ArmEvent::EditedLedgerOrReceipt
    )
}

/// The arms of the test: arm A is this system; the others are rivals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arm {
    A,
    Rival,
}

/// What a false certificate does to the cells in which the arm used that proof kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FalseCertConsequence {
    /// A rival: the cells have no ratio for that arm and the verdict is `disqualified`; nothing is awarded to the
    /// other arm.
    Disqualified,
    /// Arm A: the proof kind is suspended, its cells fall to `Tested`, and KILL-AUGUR-FALSECERT decides the cause.
    ProofKindSuspendedCellsTested,
}

/// KILL-TENFOLD-CERT's consequence for an arm.
#[must_use]
pub const fn false_certificate(arm: Arm) -> FalseCertConsequence {
    match arm {
        Arm::A => FalseCertConsequence::ProofKindSuspendedCellsTested,
        Arm::Rival => FalseCertConsequence::Disqualified,
    }
}

/// Whether an arm's transcript carries a canary value the adjudicator planted in a sealed world (a leak).
#[must_use]
pub fn transcript_leaks(transcript: &str, canaries: &[&str]) -> bool {
    canaries
        .iter()
        .any(|c| !c.is_empty() && transcript.contains(c))
}

/// How far a leak reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeakExtent {
    /// The affected cells are known.
    Bounded,
    /// The extent cannot be bounded.
    Unbounded,
}

/// A proposed response to a leak.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeakResponse {
    /// The affected cells are void for that arm and their families retired at once.
    VoidCellsRetireFamilies,
    /// The whole gate is void and re-run on a rotated suite.
    VoidGateRerunRotated,
    /// Exclude the affected runs and keep the rest of the cell: never allowed.
    DropAffectedRuns,
}

/// Why a leak response is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeakRefusal {
    /// A leak is never repaired by excluding the affected runs and keeping the rest of the cell.
    RepairByExclusion,
    /// The extent cannot be bounded, so the whole gate is void.
    UnboundedNeedsVoidGate,
}

/// KILL-TENFOLD-LEAK's rule on a proposed response.
pub const fn check_leak_response(
    extent: LeakExtent,
    response: LeakResponse,
) -> Result<(), LeakRefusal> {
    match (extent, response) {
        (_, LeakResponse::DropAffectedRuns) => Err(LeakRefusal::RepairByExclusion),
        (LeakExtent::Unbounded, LeakResponse::VoidCellsRetireFamilies) => {
            Err(LeakRefusal::UnboundedNeedsVoidGate)
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::register::kill::{
        KillDecision, KillDueContext, KillOutcome, SeededKillRow, decisions_in_force,
        due_kill_gates,
    };
    use crate::register::ledger::seeded_kill_rows;
    use crate::register::validate::{Register, ValidationContext, parse_and_validate_bytes};

    const RHEX: &str = "1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d";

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

    /// Replay base: this group's seeds, and every other kill row of `reg` (other groups) at its current text.
    fn replay_seeds(reg: &Register) -> BTreeMap<String, SeededKillRow> {
        let mut seeds = seeded_kill_rows(SEEDS);
        for g in reg
            .gates
            .iter()
            .filter(|g| g.is_kill() && !seeded_ids().contains(g.id.as_str()))
        {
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
            "{{ exit = \"{exit}\", {scope}outcome = \"{outcome}\", adr = \"docs/adr/ADR-{id}-{exit}.md\", date = \"2027-03-01\", session = \"s-decide\", receipts = [\"{RHEX}\"] }}"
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

    fn due_exits(reg: &Register, id: &str) -> Vec<usize> {
        (0..=8)
            .filter(|m| {
                due_kill_gates(reg, &format!("M{m}"), &KillDueContext::default())
                    .iter()
                    .any(|i| i.gate_id == id)
            })
            .collect()
    }

    /// AC1 and AC3: seven rows with their fields, decided, mode, reread, reads and scope kind.
    #[test]
    fn seven_rows() {
        assert_eq!(SEEDS.len(), 7);
        assert_eq!(seeded_ids().len(), 7, "seed identifiers are unique");
        let reg = committed();
        for s in SEEDS {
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
        let fields = |id: &str| {
            let s = seed(id);
            (s.decided, s.mode, s.reread)
        };
        assert_eq!(
            fields(KILL_TENFOLD_LEVER),
            ("M1", KillMode::Exit, &["M2"][..])
        );
        for id in PER_CELL {
            assert_eq!(fields(id), ("M3", KillMode::Exit, &["M7"][..]), "{id}");
        }
        for id in [KILL_TENFOLD_CERT, KILL_TENFOLD_LEAK] {
            assert_eq!(fields(id), ("M3", KillMode::Standing, &[][..]), "{id}");
        }
        // Step 2a's reads.
        assert_eq!(
            seed(KILL_TENFOLD_SPEED).reads,
            ["GATE-TENFOLD-06", "GATE-TENFOLD-07"]
        );
        assert_eq!(
            seed(KILL_TENFOLD_TIE).reads,
            ["GATE-TENFOLD-06", "GATE-TENFOLD-07", "GATE-TENFOLD-13"]
        );
        assert_eq!(
            seed(KILL_TENFOLD_CERT).reads,
            ["GATE-TENFOLD-06", "GATE-TENFOLD-07", "KILL-AUGUR-FALSECERT"]
        );
        assert_eq!(seed(KILL_TENFOLD_LEAK).reads, ["GATE-TENFOLD-04"]);
        assert_eq!(
            seed(KILL_TENFOLD_LEVER).reads,
            ["GATE-TENFOLD-02", "GATE-TENFOLD-09"]
        );
        assert_eq!(seed(KILL_TENFOLD_ADJ).reads, ["GATE-TENFOLD-05"]);
        assert_eq!(
            seed(KILL_TENFOLD_REACH).reads,
            ["GATE-TENFOLD-04", "GATE-TENFOLD-10"]
        );
        for r in SEEDS
            .iter()
            .flat_map(|s| s.reads.iter())
            .filter(|r| r.starts_with("GATE-"))
        {
            assert!(reg.get(r).is_some(), "{r} is a row of the register");
        }
    }

    #[test]
    fn text_equals_seed() {
        let reg = committed();
        for s in SEEDS {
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
            .map(|s| (s.id.to_owned(), s.seed_hash()))
            .collect();
        assert_eq!(
            listed, want,
            "{IDS_PATH} must list every row with kill_row_seed_hash"
        );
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
            assert!(
                ours.is_empty(),
                "replay from the seeds must be clean: {ours:?}"
            );
        }
        // RC-11: one changed character of a seeded fallback, with no amendment, is caught naming row and field.
        let anchor = "A leak is never repaired by excluding the affected runs";
        assert_eq!(text.matches(anchor).count(), 1);
        let edited = text.replacen(
            anchor,
            "A leak is rarely repaired by excluding the affected runs",
            1,
        );
        let errs = parse_and_validate_bytes(edited.as_bytes(), "rc11.toml", &ctx)
            .expect_err("edit caught");
        assert!(
            errs.iter()
                .any(|v| v.gate_id.as_deref() == Some(KILL_TENFOLD_LEAK)
                    && v.field.as_deref() == Some("fallback")),
            "a hand edit of KILL-TENFOLD-LEAK's fallback must name the row and field: {errs:?}"
        );
    }

    /// AC2: the two standing rows are due at every exit from M3; KILL-TENFOLD-CERT also falls due where
    /// KILL-AUGUR-FALSECERT fires (one event seen from the test), through the general `reads` rule.
    #[test]
    fn standing_two() {
        let reg = committed();
        for id in [KILL_TENFOLD_CERT, KILL_TENFOLD_LEAK] {
            assert_eq!(due_exits(&reg, id), [3, 4, 5, 6, 7, 8], "{id}");
        }
        let counts: Vec<usize> = (0..=8)
            .map(|m| {
                due_kill_gates(&reg, &format!("M{m}"), &KillDueContext::default())
                    .iter()
                    .filter(|i| seeded_ids().contains(i.gate_id.as_str()))
                    .count()
            })
            .collect();
        assert_eq!(counts, vec![0, 1, 1, 6, 2, 2, 2, 6, 2]);
        // A fired KILL-AUGUR-FALSECERT (a stand-in, whether or not N40-26's row is present) at M2.
        let mut r = reg.clone();
        r.gates.retain(|g| g.id != "KILL-AUGUR-FALSECERT");
        let mut falsecert = r.get(KILL_TENFOLD_LEAK).expect("row").clone();
        falsecert.id = "KILL-AUGUR-FALSECERT".to_owned();
        falsecert.kill.decided = Some("M1".to_owned());
        falsecert.kill.decisions = vec![KillDecision {
            outcome: KillOutcome::Fired,
            adr: "docs/adr/ADR-KILL-AUGUR-FALSECERT-M2.md".to_owned(),
            date: "2027-04-01".to_owned(),
            session: "s-decide".to_owned(),
            receipts: vec![],
            exit: Some("M2".to_owned()),
            scope: None,
            reading: None,
            deferred_to: None,
            reason: None,
            fallback_form: None,
        }];
        r.gates.push(falsecert);
        let item = due_kill_gates(&r, "M2", &KillDueContext::default())
            .into_iter()
            .find(|i| i.gate_id == KILL_TENFOLD_CERT)
            .expect("KILL-TENFOLD-CERT due where KILL-AUGUR-FALSECERT fires");
        assert_eq!(item.follows.as_deref(), Some("KILL-AUGUR-FALSECERT"));
    }

    /// AC3: KILL-TENFOLD-LEVER is due at M1 and M2 only, and takes a decision at each.
    #[test]
    fn lever_two_decisions() {
        let reg = committed();
        assert_eq!(due_exits(&reg, KILL_TENFOLD_LEVER), [1, 2]);
        let entries = [
            entry(KILL_TENFOLD_LEVER, "M1", None, "not-fired"),
            entry(KILL_TENFOLD_LEVER, "M2", None, "fired"),
        ];
        let r = load(
            &with_decisions(&gates_text(), KILL_TENFOLD_LEVER, &entries),
            &ValidationContext::default(),
        )
        .expect("an entry at M1 and one at M2 load");
        let row = r.get(KILL_TENFOLD_LEVER).expect("row");
        assert_eq!(row.kill.decisions.len(), 2);
        assert_eq!(
            decisions_in_force(row, &r)[&None].outcome,
            KillOutcome::Fired,
            "the M2 reading is in force"
        );
    }

    /// AC4: one record per cell per gate at M3 and M7; a cell scope on the whole rows is refused.
    #[test]
    fn per_cell_decisions() {
        let mut text = gates_text();
        for id in PER_CELL {
            let entries: Vec<String> = ["M3", "M7"]
                .iter()
                .flat_map(|exit| {
                    ["cell:quadruped", "cell:manipulator"]
                        .map(|c| entry(id, exit, Some(c), "not-fired"))
                })
                .collect();
            text = with_decisions(&text, id, &entries);
        }
        let r = load(&text, &ValidationContext::default()).expect("per-cell entries load");
        for id in PER_CELL {
            let row = r.get(id).expect("row");
            assert_eq!(row.kill.scope_kind, Some(ScopeKind::Cell), "{id}");
            assert_eq!(
                row.kill.decisions.len(),
                4,
                "{id}: two cells at M3 and at M7"
            );
            let force = decisions_in_force(row, &r);
            assert_eq!(force.len(), 2, "{id}: one entry in force per cell");
            assert!(!force.contains_key(&None));
        }
        for (id, exit) in [
            (KILL_TENFOLD_LEVER, "M1"),
            (KILL_TENFOLD_CERT, "M3"),
            (KILL_TENFOLD_LEAK, "M3"),
        ] {
            let e = entry(id, exit, Some("cell:quadruped"), "not-fired");
            let errs = load(
                &with_decisions(&gates_text(), id, &[e]),
                &ValidationContext::default(),
            )
            .expect_err("a cell scope on a whole row is refused");
            assert!(
                errs.iter().any(|x| x.starts_with("decision-scope-invalid")),
                "{id}: {errs:?}"
            );
        }
    }

    #[test]
    fn speed_threshold() {
        assert!(speed_fired(Ratio::new(299, 100), false), "R̂ = 2.99 fires");
        assert!(
            !speed_fired(Ratio::new(300, 100), false),
            "R̂ = 3.00 does not"
        );
        assert!(
            speed_fired(Ratio::new(20, 1), true),
            "the futility monitor stops the cell"
        );
        assert!(seed(KILL_TENFOLD_SPEED).trigger.contains("R̂ is below 3"));
    }

    #[test]
    fn tie_either_clause() {
        let r = Ratio::new;
        let m = |b, w, f| ArmMeasure { b, w, f };
        let nothing = m(100, 100, 10);
        assert!(
            tie_fired(true, r(3, 2), nothing, nothing),
            "RMT_C ÷ RMT_A = 1.5 is within the factor"
        );
        assert!(!tie_fired(true, r(151, 100), nothing, nothing));
        assert!(
            !tie_fired(false, r(1, 1), nothing, nothing),
            "a narrower accepted scope is no tie"
        );
        assert!(
            tie_fired(false, r(2, 1), m(32, 2, 1), m(64, 4, 2)),
            "r_T = r_C = 0.8 fires the second clause"
        );
        assert!(
            !tie_fired(false, r(2, 1), m(32, 2, 1), m(32, 3, 1)),
            "r_C = 0.68 does not"
        );
        assert!(
            !tie_fired(false, r(10, 1), m(1_000, 200, 20), m(1_000, 200, 20)),
            "ten times faster than arm C is no tie, although arm C saves 40/49 of the time"
        );
        assert!(
            !tie_fired(false, r(2, 1), m(10, 1, 10), m(10, 1, 10)),
            "no gain over arm B, nothing to recover"
        );
    }

    /// Step 3: what does not disqualify, and what also does.
    #[test]
    fn not_disqualifying() {
        for e in [
            ArmEvent::TruthfulUnknown,
            ArmEvent::RefusedCertificate,
            ArmEvent::NarrowerScopeCertificate,
            ArmEvent::ResourceCapBreach,
        ] {
            assert!(!disqualifies(e), "{e:?}");
        }
        for e in [
            ArmEvent::FalseCertificate,
            ArmEvent::ChangeAfterFreeze,
            ArmEvent::AdjudicatingSimulatorUsedInDevelopment,
            ArmEvent::EditedLedgerOrReceipt,
        ] {
            assert!(disqualifies(e), "{e:?}");
        }
    }

    /// Negative control: a planted false certificate disqualifies a rival; for arm A the proof kind is suspended.
    #[test]
    fn planted_false_certificate() {
        assert!(disqualifies(ArmEvent::FalseCertificate));
        assert_eq!(
            false_certificate(Arm::Rival),
            FalseCertConsequence::Disqualified
        );
        assert_eq!(
            false_certificate(Arm::A),
            FalseCertConsequence::ProofKindSuspendedCellsTested
        );
        let f = seed(KILL_TENFOLD_CERT).fallback;
        assert!(
            f.contains("the cell's verdict is `disqualified`")
                && f.contains("its cells fall to `Tested`"),
            "{f}"
        );
    }

    /// Negative controls: a canary in a transcript voids the cell; a leak "repaired" by dropping the affected runs
    /// is refused, and an unbounded leak voids the gate.
    #[test]
    fn leak_controls() {
        let canaries = ["canary-7f3a9c", "canary-0b11d2"];
        assert!(transcript_leaks(
            "step 12: probe at canary-0b11d2 returned",
            &canaries
        ));
        assert!(!transcript_leaks("step 12: probe returned", &canaries));
        assert_eq!(
            check_leak_response(LeakExtent::Bounded, LeakResponse::DropAffectedRuns),
            Err(LeakRefusal::RepairByExclusion)
        );
        assert_eq!(
            check_leak_response(LeakExtent::Unbounded, LeakResponse::DropAffectedRuns),
            Err(LeakRefusal::RepairByExclusion)
        );
        assert_eq!(
            check_leak_response(LeakExtent::Bounded, LeakResponse::VoidCellsRetireFamilies),
            Ok(())
        );
        assert_eq!(
            check_leak_response(LeakExtent::Unbounded, LeakResponse::VoidCellsRetireFamilies),
            Err(LeakRefusal::UnboundedNeedsVoidGate)
        );
        assert_eq!(
            check_leak_response(LeakExtent::Unbounded, LeakResponse::VoidGateRerunRotated),
            Ok(())
        );
    }

    /// RC-10: KILL-TENFOLD-SPEED's threshold changed by an amendment dated after GATE-TENFOLD-06's first receipt.
    #[test]
    fn threshold_changed_after_sealed_run() {
        let text = gates_text();
        let reg = committed();
        let old = seed(KILL_TENFOLD_SPEED).trigger;
        let lowered = old.replacen("below 3", "below 2", 1);
        assert_ne!(lowered, old);
        let live = format!("trigger = \"{old}\"");
        assert_eq!(text.matches(&live).count(), 1);
        let planted = |date: &str| {
            format!(
                "{}\n[[amendment]]\nid = \"AMD-9028\"\ngate = \"{KILL_TENFOLD_SPEED}\"\nfield = \"trigger\"\nold = \"{old}\"\nnew = \"{lowered}\"\nreason = \"ratio threshold eased\"\ndate = \"{date}\"\ncommit = \"2828282828282828282828282828282828282828\"\n",
                text.replacen(&live, &format!("trigger = \"{lowered}\""), 1)
            )
        };
        let mut ctx = seeded_ctx(&reg);
        ctx.kill.gate_earliest_receipt_ts.insert(
            "GATE-TENFOLD-06".to_owned(),
            "2027-08-01T12:00:00Z".to_owned(),
        );
        let late = reasons_for(&planted("2027-08-01T13:00:00Z"), &ctx, KILL_TENFOLD_SPEED);
        assert!(
            late.iter().any(|r| r == "amended-after-measurement"),
            "{late:?}"
        );
        assert!(reasons_for(&planted("2027-08-01T11:00:00Z"), &ctx, KILL_TENFOLD_SPEED).is_empty());
    }

    /// AC5 and the known answers: the fixed numbers of step 4 are in the seeded text, and read on both sides.
    #[test]
    fn fixed_numbers() {
        let t = |id: &str| seed(id).trigger;
        assert!(t(KILL_TENFOLD_SPEED).contains("below 3"));
        assert!(
            t(KILL_TENFOLD_TIE).contains("within a factor of 1.5")
                && t(KILL_TENFOLD_TIE).contains("at least 0.8")
        );
        assert!(t(KILL_TENFOLD_LEVER).contains("under 10%"));
        let reach = t(KILL_TENFOLD_REACH);
        for w in [
            "at least 0.8 at a true ratio of 15",
            "at most 0.05 at a true ratio of 5",
            "at least 10",
        ] {
            assert!(reach.contains(w), "{w}");
        }
        assert!(seed(KILL_TENFOLD_LEVER).fallback.contains("1/0.9 = 1.11"));
        assert!(lever_fired(Ratio::new(9, 100)) && !lever_fired(Ratio::new(10, 100)));
        assert_eq!(
            removal_ceiling(Ratio::new(1, 10)),
            Ratio::new(10, 9),
            "1/0.9"
        );
        assert!(
            !removal_ceiling(Ratio::new(1, 10)).above(112, 100)
                && removal_ceiling(Ratio::new(1, 10)).above(111, 100)
        );
        let ok = PreAnalysis {
            p_tenfold_at_15: Ratio::new(8, 10),
            p_withdrawn_at_5: Ratio::new(5, 100),
            guard_reachable: true,
            horizon_cap: Ratio::new(10, 1),
        };
        assert!(!reach_fails(ok), "every condition met at its boundary");
        assert!(reach_fails(PreAnalysis {
            p_tenfold_at_15: Ratio::new(79, 100),
            ..ok
        }));
        assert!(reach_fails(PreAnalysis {
            p_withdrawn_at_5: Ratio::new(6, 100),
            ..ok
        }));
        assert!(reach_fails(PreAnalysis {
            guard_reachable: false,
            ..ok
        }));
        assert!(reach_fails(PreAnalysis {
            horizon_cap: Ratio::new(99, 10),
            ..ok
        }));
    }
}
