//! Fallback ledger, group 1 (`N40-23`): the thirteen kill gates of the foundations and the mathematical
//! spine (Lemma and the suite, §12.6; Marrow, §13.10; Skeleton, §14.15; Sinew, §15.14; the physics sibling,
//! §33.8), and the four rows the group enters by `introduce` amendment (KILL-SINEW-SEA, §15.9, and the Marrow
//! pilots' rows KILL-MARROW-WREATH, KILL-MARROW-LATTICE and KILL-MARROW-INERTIA).
//!
//! [`SEEDS`] is the ledger text of the thirteen rows, byte for byte; [`INTRODUCED`] the text of the four
//! `introduce` amendments, counted in none of the thirteen. [`IDS_PATH`] is the `--live --ids` list of both
//! with their seed hashes. The trigger functions below evaluate the triggers whose conditions are numbers, so
//! a decision bead reads the same thresholds the ledger states (two weeks and 20% for KILL-FSIM, 50% for
//! KILL-LEMMA, 10⁻² for KILL-MARROW-GUARD, 20% for KILL-SKEL-SUBST, 1.5 times and 20% for KILL-SINEW-ROWS),
//! and keep each gate's own threshold apart from its kill trigger: inside the gap the capability is partial,
//! not killed.
//!
//! KILL-SKEL-PORT reads the decision of KILL-TREEOP (N40-24's row): `kill::due_kill_gates` puts its decision
//! in the due list of the exit at which KILL-TREEOP is decided `fired` or `not-reached`.
//!
//! Determinism class D0: pure functions over their inputs; prints nothing (rule L-7).

use super::LedgerSeed;
use crate::register::kill::{KillMode, KillOutcome};

/// Repository-relative path of this group's `--live --ids` list (`<KILL-ID> <kill_row_seed_hash>`).
pub const IDS_PATH: &str = "crates/frob-conformance/tests/fixtures/kill_ledger/foundations.ids";

pub const KILL_FSIM: &str = "KILL-FSIM";
pub const KILL_SKEL_PORT: &str = "KILL-SKEL-PORT";
/// The Kinesis kill gate KILL-SKEL-PORT reads (§16; its row is `N40-24`'s).
pub const KILL_TREEOP: &str = "KILL-TREEOP";
pub const KILL_SINEW_SEA: &str = "KILL-SINEW-SEA";
pub const KILL_SINEW_ROTOR: &str = "KILL-SINEW-ROTOR";

/// The thirteen seeded rows of the group (`N40-23` step 1), in ledger order.
pub const SEEDS: &[LedgerSeed] = &[
    LedgerSeed {
        id: "KILL-FSIM",
        section: "33.8",
        consumers: &[],
        trigger: "INT-FSIM-01 cannot pass within two weeks of M0 effort, or its cold check exceeds the machine envelope, or upstream breakage exceeds 20% of working days in any four-week window (BET-04)",
        fallback: "(a) One pinned FrankenSim worker process per device exchanging whole jobs through the airlock traits. (b) Only if (a) fails INT-FSIM-18 or the pin can no longer be built: lift the minimal referee set with provenance headers and golden tests, and state lift-only",
        decided: "M0",
        mode: KillMode::Rolling,
        reads: &["INT-FSIM-01", "INT-FSIM-18"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-FAMILYCERT",
        section: "12.6",
        consumers: &[],
        trigger: "At the partial ten-fold gate no family certificate has decided a cell that the generic comparator of D-17 leaves undecided at equal cost",
        fallback: "Mission answers come from the generic solvers alone and still ship in the bundle format; the specialized projections are removed",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-TENFOLD-06"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-LEMMA",
        section: "12.6",
        consumers: &[],
        trigger: "GATE-LEMMA-01 below 50% after one repair cycle",
        fallback: "Certificates become exact-rational randomized identity tests recorded as `Tested`; the word certificate leaves kernel manifests",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &["GATE-LEMMA-01"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-REFLECT",
        section: "12.6",
        consumers: &[],
        trigger: "GATE-LEMMA-05 fails after one repair cycle, or no reflector's closure avoids the blocked modules",
        fallback: "Instance certificates stay `Certified`; reflection is parked in Appendix C",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &["GATE-LEMMA-05"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-MARROW-BLOCKS",
        section: "13.10",
        consumers: &[],
        trigger: "GATE-MARROW-04 fails after one repair cycle, or exact field arithmetic for n ≤ 12 exceeds its bit budget",
        fallback: "Equivariant layers by Reynolds projection in `f64` with an idempotence test, classed `Tested`; the free-parameter count is read from the projection's rank",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-MARROW-04"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-MARROW-GUARD",
        section: "13.10",
        consumers: &[],
        trigger: "Fallback rate above 10⁻² on the contact battery on either GPU backend, or the exact path cannot be made bit-identical across backends",
        fallback: "Strict predicates are evaluated exactly only on `strict` and the referee; GPU tiers mark worlds that came within E of a boundary and the sampled referee re-runs them",
        decided: "M2",
        mode: KillMode::Exit,
        reads: &["GATE-MARROW-05"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SKEL-ALIAS",
        section: "14.15",
        consumers: &[],
        trigger: "Stage 8 returns a witness that a hand-built policy defeats, or decides fewer than half of the planted cases within budget",
        fallback: "Stage 8 becomes an advisory report built on A-14 coverage and refuses nothing",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-SKEL-04"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SKEL-PORT",
        section: "14.15",
        consumers: &[],
        trigger: "PO-SKEL-04 fails, or the tree-operator route of §16 is not funded (KILL-TREEOP)",
        fallback: "No limb port packets; all dynamics go through the whole-model path",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &["PO-SKEL-04", "KILL-TREEOP"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SKEL-SEXPR",
        section: "14.15",
        consumers: &[],
        trigger: "INV-SKEL-04 cannot be held after one repair cycle",
        fallback: "The S-expression view is removed; JSON is the only syntax",
        decided: "M1",
        mode: KillMode::Exit,
        reads: &["GATE-SKEL-05"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SKEL-SUBST",
        section: "14.15",
        consumers: &[],
        trigger: "A reused product differs from its recompiled value after one repair cycle, or leaf-local reuse saves less than 20% of compile time on the archetypes",
        fallback: "Every substitution is global; the memo graph keeps subterm reuse by content hash only",
        decided: "M1",
        mode: KillMode::Exit,
        reads: &["GATE-SKEL-06"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SINEW-AGE",
        section: "15.14",
        consumers: &[],
        trigger: "The ageing law fails its pilot, or no card with ageing coefficients better than `assumed` exists when the lifecycle work of §31 is funded",
        fallback: "f_Q and f_R are user-set constants per scenario, with no evolution law",
        decided: "M6",
        mode: KillMode::PilotBeforeFunding,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SINEW-ROTOR",
        section: "15.14",
        consumers: &[],
        trigger: "The hover known answer or the port balance fails, or the hybrid variant has no consumer when frontier physics is funded",
        fallback: "The rotor port and the variant are withdrawn",
        decided: "M6",
        mode: KillMode::Exit,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SINEW-ROWS",
        section: "15.14",
        consumers: &[],
        trigger: "With stiction rows on, the fast-tier solve needs more than 1.5 times the Newton iterations of the smooth-friction model on the contact battery, or throughput falls by more than 20%, after one repair cycle",
        fallback: "Throughput tiers apply regularized friction as a force; the rows stay on the referee and `strict`; smooth-model results carry a flag and the fidelity ledger measures the gap",
        decided: "M2",
        mode: KillMode::Exit,
        reads: &[],
        reread: &[],
    },
];

/// The four rows entered by `introduce` amendments (`N40-23` step 1a and the round-4 review note on the
/// Marrow pilots), in amendment order. Each is `pilot-before-funding`: its trigger is the pilot's falsifier
/// and its fallback the pilot record's `fallback.ships`.
pub const INTRODUCED: &[LedgerSeed] = &[
    LedgerSeed {
        id: "KILL-SINEW-SEA",
        section: "15.9",
        consumers: &[],
        trigger: "The series-elastic pilot's falsifier holds (the stepped two-mass resonance differs by more than 1% from √(k·(J₁ + J₂)/(J₁·J₂)) at the referee step) and no remedy inside the referee's design passes",
        fallback: "Rigid transmissions with backlash rows; results flagged compliance not modelled",
        decided: "M6",
        mode: KillMode::PilotBeforeFunding,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-MARROW-WREATH",
        section: "13.6",
        consumers: &[],
        trigger: "A nested element fails the equivariance law in the pilot, or N13-26's simulator equivariance test fails after one repair cycle",
        fallback: "Flat Γ_obs tying; nested tying dropped without replacement and N13-26 closed unbuilt",
        decided: "M4",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-MARROW-02"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-MARROW-LATTICE",
        section: "13.10",
        consumers: &[],
        trigger: "One wrong mobility in the pilot (a decided lattice answer that differs from the exact rank at an admitted sample, or a number for Bennett)",
        fallback: "The rank of the constraint Jacobian at exact rational sample points (A-01's Solid method), the analysis saying `rank` as its method; the lattice branch is dropped without replacement",
        decided: "M1",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-C-01"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-MARROW-INERTIA",
        section: "13.10",
        consumers: &[],
        trigger: "The falsifier of PILOT-MARROW-03 holds (an indefinite intermediate at a tabulated geodesic point, or the transport identity violated), or the falsifier of PILOT-C-03 holds (no fewer infeasible iterates and no better recovery at equal data)",
        fallback: "Euclidean fit projected onto the cone (arm B of N10a-13), the equivalent of the log-Cholesky parameterization with a positivity test; the affine-invariant step is not built",
        decided: "M5",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-MARROW-03", "PILOT-C-03"],
        reread: &[],
    },
];

/// Working days of M0 effort within which INT-FSIM-01 must pass (two weeks).
pub const FSIM_EFFORT_WORKING_DAYS: u32 = 10;
/// The machine envelope of INT-FSIM-01's cold check: one hour, 16 GiB, 8 cores.
pub const FSIM_COLD_CHECK_MAX_SECONDS: u64 = 3_600;
pub const FSIM_COLD_CHECK_MAX_BYTES: u64 = 16 * 1024 * 1024 * 1024;
pub const FSIM_COLD_CHECK_MAX_CORES: u32 = 8;
/// Working days in a four-week window of the breakage log of the sibling pins.
pub const FSIM_WINDOW_WORKING_DAYS: usize = 20;

/// What KILL-FSIM's three alternative triggers read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FsimEvidence<'a> {
    pub int_fsim_01_passed: bool,
    /// Working days of M0 effort spent on INT-FSIM-01 so far.
    pub m0_effort_working_days: u32,
    pub cold_check_seconds: u64,
    pub cold_check_peak_bytes: u64,
    pub cold_check_cores: u32,
    /// One entry per working day since the pin was taken: `true` when upstream breakage stopped the build.
    pub breakage_by_working_day: &'a [bool],
}

/// Upstream breakage above 20% of the working days of some four-week window. Only full windows count: a
/// log shorter than four weeks has no window to read yet.
#[must_use]
pub fn fsim_breakage_exceeded(breakage_by_working_day: &[bool]) -> bool {
    breakage_by_working_day
        .windows(FSIM_WINDOW_WORKING_DAYS)
        .any(|w| w.iter().filter(|broken| **broken).count() * 5 > w.len())
}

/// The cold check exceeds the machine envelope (one hour, 16 GiB, 8 cores).
#[must_use]
pub const fn fsim_cold_check_outside_envelope(e: &FsimEvidence<'_>) -> bool {
    e.cold_check_seconds > FSIM_COLD_CHECK_MAX_SECONDS
        || e.cold_check_peak_bytes > FSIM_COLD_CHECK_MAX_BYTES
        || e.cold_check_cores > FSIM_COLD_CHECK_MAX_CORES
}

/// KILL-FSIM (BET-04): INT-FSIM-01 cannot pass within two weeks of M0 effort, or its cold check exceeds the
/// machine envelope, or upstream breakage exceeds 20% of working days in any four-week window. Each clause
/// decides alone; the row is rolling, so the same reading is made again at every exit.
#[must_use]
pub fn kill_fsim_fired(e: &FsimEvidence<'_>) -> bool {
    let no_pass_in_time =
        !e.int_fsim_01_passed && e.m0_effort_working_days >= FSIM_EFFORT_WORKING_DAYS;
    no_pass_in_time
        || fsim_cold_check_outside_envelope(e)
        || fsim_breakage_exceeded(e.breakage_by_working_day)
}

/// GATE-LEMMA-01: at least 80% of derived kernels carry a replayable instance certificate.
#[must_use]
pub const fn gate_lemma_01_passes(certified: u64, derived: u64) -> bool {
    derived > 0 && certified as u128 * 5 >= derived as u128 * 4
}

/// KILL-LEMMA (BET-11): GATE-LEMMA-01 below 50% after one repair cycle. Between 50% and 80% the gate fails
/// and the kill gate does not fire: the capability is partial and says so.
#[must_use]
pub const fn kill_lemma_fired(certified: u64, derived: u64, repair_cycles: u32) -> bool {
    repair_cycles >= 1 && derived > 0 && (certified as u128) * 2 < derived as u128
}

/// One GPU backend's run of the contact battery for KILL-MARROW-GUARD.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuardRun {
    /// Worlds whose `Guarded` predicate fell back to the exact path.
    pub fallbacks: u64,
    pub worlds: u64,
}

/// GATE-MARROW-05's target: a fallback rate below 10⁻³.
#[must_use]
pub const fn guard_rate_meets_target(r: GuardRun) -> bool {
    r.worlds > 0 && (r.fallbacks as u128) * 1_000 < r.worlds as u128
}

/// KILL-MARROW-GUARD: a fallback rate above 10⁻² on the contact battery on either GPU backend, or the exact
/// path cannot be made bit-identical across backends. Between 10⁻³ and 10⁻² the rate is recorded and the
/// mechanism stays.
#[must_use]
pub fn kill_marrow_guard_fired(backends: &[GuardRun], exact_path_bit_identical: bool) -> bool {
    !exact_path_bit_identical
        || backends
            .iter()
            .any(|r| (r.fallbacks as u128) * 100 > r.worlds as u128)
}

/// KILL-SKEL-ALIAS: stage 8 returns a witness that a hand-built policy defeats, or decides fewer than half
/// of the planted cases within budget. (GATE-SKEL-04's own bar is at least 36 of the 40 decided correctly.)
#[must_use]
pub const fn kill_skel_alias_fired(
    witness_defeated_by_hand_policy: bool,
    decided_within_budget: u32,
    planted: u32,
) -> bool {
    witness_defeated_by_hand_policy || (decided_within_budget as u64) * 2 < planted as u64
}

/// KILL-SKEL-SUBST: a reused product differs from its recompiled value after one repair cycle, or leaf-local
/// reuse saves less than 20% of compile time on the archetypes (`global_ns` the compile time with every
/// substitution global, `leaf_local_ns` with leaf-local reuse).
#[must_use]
pub const fn kill_skel_subst_fired(
    reuse_differs: bool,
    repair_cycles: u32,
    global_ns: u64,
    leaf_local_ns: u64,
) -> bool {
    let saving_below_20pct =
        leaf_local_ns >= global_ns || ((global_ns - leaf_local_ns) as u128) * 5 < global_ns as u128;
    (reuse_differs && repair_cycles >= 1) || saving_below_20pct
}

/// KILL-SINEW-ROWS: with stiction rows on, the fast-tier solve needs more than 1.5 times the Newton
/// iterations of the smooth-friction model on the contact battery, or throughput falls by more than 20%,
/// after one repair cycle.
#[must_use]
pub const fn kill_sinew_rows_fired(
    iterations_rows: u64,
    iterations_smooth: u64,
    throughput_rows: u64,
    throughput_smooth: u64,
    repair_cycles: u32,
) -> bool {
    let iterations_over = (iterations_rows as u128) * 2 > (iterations_smooth as u128) * 3;
    let throughput_fell = (throughput_rows as u128) * 5 < (throughput_smooth as u128) * 4;
    repair_cycles >= 1 && (iterations_over || throughput_fell)
}

/// KILL-SKEL-PORT: PO-SKEL-04 fails, or the tree-operator route of §16 is not funded (KILL-TREEOP decided
/// `fired`, or `not-reached`).
#[must_use]
pub const fn kill_skel_port_fired(po_skel_04_failed: bool, treeop: Option<KillOutcome>) -> bool {
    po_skel_04_failed || matches!(treeop, Some(KillOutcome::Fired | KillOutcome::NotReached))
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::gates_v0::GateRegistry;
    use crate::register::kill::{
        KillDecision, KillDueContext, KillDueStatus, SeededKillRow, due_kill_gates,
        effective_fallback_text, format_introduce_inline_table,
    };
    use crate::register::ledger::seeded_kill_rows;
    use crate::register::validate::{Register, ValidationContext, parse_and_validate_bytes};

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn gates_text() -> String {
        fs::read_to_string(repo_root().join("registries/gates.toml"))
            .expect("read registries/gates.toml")
    }

    fn committed() -> Register {
        match parse_and_validate_bytes(
            gates_text().as_bytes(),
            "registries/gates.toml",
            &ValidationContext::default(),
        ) {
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

    /// Replay base for a whole-register load: this group's seeds, and every other kill row of `reg` (other
    /// groups) at its current text, except the identifiers in `unseeded`, which must enter by amendment.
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

    fn violations_for(text: &str, ctx: &ValidationContext, id: &str) -> Vec<String> {
        match parse_and_validate_bytes(text.as_bytes(), "planted.toml", ctx) {
            Ok(_) => Vec::new(),
            Err(v) => v
                .iter()
                .filter(|x| x.gate_id.as_deref() == Some(id))
                .map(|x| x.reason.to_string())
                .collect(),
        }
    }

    fn decision(outcome: KillOutcome, gate: &str, exit: &str) -> KillDecision {
        KillDecision {
            outcome,
            adr: format!("docs/adr/ADR-{gate}-{exit}.md"),
            date: "2027-04-01".to_owned(),
            session: "s-decide".to_owned(),
            receipts: vec![],
            exit: Some(exit.to_owned()),
            scope: None,
            reading: None,
            deferred_to: None,
            reason: None,
            fallback_form: None,
        }
    }

    #[test]
    fn thirteen_rows() {
        assert_eq!(SEEDS.len(), 13);
        assert_eq!(seeded_ids().len(), 13, "seed identifiers are unique");
        assert!(
            seeded_ids().is_disjoint(&introduced_ids()),
            "the introduced rows are counted in none of the thirteen"
        );
        let reg = committed();
        for s in SEEDS.iter().chain(INTRODUCED) {
            let rows: Vec<_> = reg.gates.iter().filter(|g| g.id == s.id).collect();
            assert_eq!(rows.len(), 1, "{} must be one row of the register", s.id);
            let g = rows[0];
            assert!(g.is_kill(), "{} is a kill record", s.id);
            assert!(g.kill.mode_explicit, "{} states its mode", s.id);
            assert!(g.kill.decisions.is_empty(), "{} is undecided", s.id);
            assert!(
                !g.section.is_empty() && !g.section.contains(',') && g.kill.decided.is_some(),
                "{} names one owner subsection and its decision point",
                s.id
            );
        }
        // AC2: KILL-FSIM rolling, KILL-SINEW-AGE pilot-before-funding, the other eleven `exit`.
        for s in SEEDS {
            let want = match s.id {
                KILL_FSIM => KillMode::Rolling,
                "KILL-SINEW-AGE" => KillMode::PilotBeforeFunding,
                _ => KillMode::Exit,
            };
            assert_eq!(reg.get(s.id).expect("row").kill.mode, want, "{} mode", s.id);
        }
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
            if s.id == KILL_SINEW_SEA {
                assert_eq!(
                    g.kill.reads,
                    vec!["PILOT-SINEW-01".to_owned()],
                    "KILL-SINEW-SEA reads amended by AMD-0026 (N15b-19)"
                );
            } else if s.id == KILL_SINEW_ROTOR {
                assert_eq!(
                    g.kill.reads,
                    vec!["PILOT-SINEW-03".to_owned()],
                    "KILL-SINEW-ROTOR reads amended by AMD-0027 (N15b-22)"
                );
            } else if s.id == "KILL-SINEW-AGE" {
                assert_eq!(
                    g.kill.reads,
                    vec!["PILOT-SINEW-04".to_owned()],
                    "KILL-SINEW-AGE reads amended by AMD-0028 (N15b-15)"
                );
            } else {
                assert_eq!(g.kill.reads, s.reads, "{} reads", s.id);
            }
            assert_eq!(g.kill.reread, s.reread, "{} reread", s.id);
            assert_eq!(g.section, s.section, "{} owner section", s.id);
            assert_eq!(g.consumers, s.consumers, "{} consumers", s.id);
        }
        // The `--live --ids` list names the thirteen rows, then the four introduced, with their seed hashes.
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
        // With the seeds as replay base (the introduced rows replaying from their amendments), no row of the
        // group needs a further amendment.
        let unseeded: Vec<&str> = INTRODUCED.iter().map(|s| s.id).collect();
        let mut ctx = ValidationContext::default();
        ctx.kill.seeded_kill_rows = Some(replay_seeds(&reg, &unseeded));
        if let Err(v) =
            parse_and_validate_bytes(gates_text().as_bytes(), "registries/gates.toml", &ctx)
        {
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
        let edited =
            gates_text().replacen("JSON is the only syntax", "JSON is the only syntaxes", 1);
        let errs = parse_and_validate_bytes(edited.as_bytes(), "rc11.toml", &ctx)
            .expect_err("edit caught");
        assert!(
            errs.iter()
                .any(|v| v.gate_id.as_deref() == Some("KILL-SKEL-SEXPR")
                    && v.field.as_deref() == Some("fallback")),
            "a hand edit of KILL-SKEL-SEXPR's fallback must name the row and field: {errs:?}"
        );
    }

    #[test]
    fn decided_by_exit() {
        // Step 2: decided M0 1, M1 2, M2 2, M3 2, M4 1, M5 3, M6 2.
        let mut by_decided = [0usize; 9];
        for s in SEEDS {
            let m: usize = s.decided[1..].parse().expect("milestone");
            by_decided[m] += 1;
        }
        assert_eq!(by_decided, [1, 2, 2, 2, 1, 3, 2, 0, 0]);
        // The due lists add KILL-FSIM, re-read at every exit after M0.
        let reg = committed();
        let mut counts = Vec::new();
        for m in 0..=8 {
            let exit = format!("M{m}");
            let due = due_kill_gates(&reg, &exit, &KillDueContext::default());
            let ours: Vec<_> = due
                .iter()
                .filter(|i| seeded_ids().contains(i.gate_id.as_str()))
                .collect();
            assert!(
                ours.iter().any(|i| i.gate_id == KILL_FSIM),
                "KILL-FSIM is due at {exit}"
            );
            assert!(
                ours.iter().all(|i| i.follows.is_none()),
                "nothing decided yet"
            );
            counts.push(ours.len());
        }
        assert_eq!(counts, vec![1, 3, 3, 3, 2, 4, 3, 1, 1]);
        let age = due_kill_gates(&reg, "M6", &KillDueContext::default())
            .into_iter()
            .find(|i| i.gate_id == "KILL-SINEW-AGE")
            .expect("KILL-SINEW-AGE due at M6");
        assert_eq!(age.status, KillDueStatus::DueWhenFundingRequested);
    }

    #[test]
    fn fsim_is_rolling() {
        let reg = committed();
        let fsim = reg.get(KILL_FSIM).expect("row");
        assert_eq!(fsim.kill.mode, KillMode::Rolling);
        assert_eq!(fsim.kill.decided.as_deref(), Some("M0"));
        assert!(
            fsim.kill.reread.is_empty(),
            "rolling with no reread list: every exit"
        );
        for m in 0..=8 {
            let exit = format!("M{m}");
            let item = due_kill_gates(&reg, &exit, &KillDueContext::default())
                .into_iter()
                .find(|i| i.gate_id == KILL_FSIM)
                .expect("due at every exit");
            assert_eq!(item.requires_reread_line_in_adr, m > 0, "{exit}");
        }
        // The three alternative triggers, each deciding alone, at their thresholds.
        let calm = [false; 40];
        let base = FsimEvidence {
            int_fsim_01_passed: false,
            m0_effort_working_days: 9,
            cold_check_seconds: 3_600,
            cold_check_peak_bytes: 16 << 30,
            cold_check_cores: 8,
            breakage_by_working_day: &calm,
        };
        assert!(
            !kill_fsim_fired(&base),
            "nine working days, envelope met, no breakage"
        );
        assert!(kill_fsim_fired(&FsimEvidence {
            m0_effort_working_days: 10,
            ..base
        }));
        assert!(!kill_fsim_fired(&FsimEvidence {
            int_fsim_01_passed: true,
            m0_effort_working_days: 30,
            ..base
        }));
        assert!(kill_fsim_fired(&FsimEvidence {
            cold_check_seconds: 3_601,
            ..base
        }));
        assert!(kill_fsim_fired(&FsimEvidence {
            cold_check_peak_bytes: (16 << 30) + 1,
            ..base
        }));
        assert!(kill_fsim_fired(&FsimEvidence {
            cold_check_cores: 9,
            ..base
        }));
        // 4 broken days in 20 is 20%, not above it; 5 is above.
        let mut log = [false; 40];
        for d in [3, 8, 12, 17] {
            log[d] = true;
        }
        assert!(!fsim_breakage_exceeded(&log));
        log[19] = true;
        assert!(fsim_breakage_exceeded(&log));
        assert!(kill_fsim_fired(&FsimEvidence {
            breakage_by_working_day: &log,
            ..base
        }));
        // Spread over two windows, five broken days never exceed 20% of any one window.
        let mut spread = [false; 40];
        for d in [0, 1, 2, 30, 31] {
            spread[d] = true;
        }
        assert!(!fsim_breakage_exceeded(&spread));
        assert!(!fsim_breakage_exceeded(&[true; 19]), "no full window yet");
    }

    /// AC4: a `fired` or `not-reached` KILL-TREEOP puts KILL-SKEL-PORT's decision in the due list of that
    /// exit, with the fallback the row names; a `not-fired` KILL-TREEOP does not.
    #[test]
    fn skel_port_follows_treeop() {
        let reg = committed();
        let port = reg.get(KILL_SKEL_PORT).expect("row");
        assert!(
            port.kill.reads.iter().any(|r| r == KILL_TREEOP),
            "reads KILL-TREEOP"
        );
        assert_eq!(port.kill.decided.as_deref(), Some("M5"));
        // KILL-TREEOP is N40-24's row: a decided stand-in replaces it (or stands in before that group lands).
        let with_treeop = |outcome: KillOutcome| -> Register {
            let mut r = reg.clone();
            r.gates.retain(|g| g.id != KILL_TREEOP);
            let mut treeop = port.clone();
            treeop.id = KILL_TREEOP.to_owned();
            treeop.section = "16.6".to_owned();
            treeop.kill.decided = Some("M3".to_owned());
            treeop.kill.reads = vec![];
            treeop.kill.decisions = vec![decision(outcome, KILL_TREEOP, "M3")];
            r.gates.push(treeop);
            r
        };
        for outcome in [KillOutcome::Fired, KillOutcome::NotReached] {
            let r = with_treeop(outcome);
            let item = due_kill_gates(&r, "M3", &KillDueContext::default())
                .into_iter()
                .find(|i| i.gate_id == KILL_SKEL_PORT)
                .unwrap_or_else(|| {
                    panic!("KILL-SKEL-PORT due at M3 after KILL-TREEOP {outcome:?}")
                });
            assert_eq!(item.follows.as_deref(), Some(KILL_TREEOP));
            assert!(
                item.status.is_missing(),
                "its own decision is still to record"
            );
            assert!(kill_skel_port_fired(false, Some(outcome)));
            // Recorded at M3, the decision adopts the row's fallback.
            let fired = decision(KillOutcome::Fired, KILL_SKEL_PORT, "M3");
            assert_eq!(
                effective_fallback_text(r.get(KILL_SKEL_PORT).expect("row"), &fired),
                "No limb port packets; all dynamics go through the whole-model path"
            );
            // Still due at its own exit.
            assert!(
                due_kill_gates(&r, "M5", &KillDueContext::default())
                    .iter()
                    .any(|i| i.gate_id == KILL_SKEL_PORT && i.follows.is_none())
            );
        }
        let r = with_treeop(KillOutcome::NotFired);
        assert!(
            !due_kill_gates(&r, "M3", &KillDueContext::default())
                .iter()
                .any(|i| i.gate_id == KILL_SKEL_PORT),
            "a not-fired KILL-TREEOP leaves KILL-SKEL-PORT at M5"
        );
        assert!(!kill_skel_port_fired(false, Some(KillOutcome::NotFired)));
        assert!(
            kill_skel_port_fired(true, None),
            "PO-SKEL-04 failing decides alone"
        );
    }

    /// A gate failing is not its kill gate firing: the gap between a gate's threshold and its trigger is the
    /// partial capability.
    #[test]
    fn gate_fail_is_not_kill_fire() {
        // GATE-LEMMA-01 at 65%: the gate fails, KILL-LEMMA does not fire.
        assert!(!gate_lemma_01_passes(65, 100));
        assert!(!kill_lemma_fired(65, 100, 1));
        assert!(gate_lemma_01_passes(80, 100));
        assert!(!kill_lemma_fired(50, 100, 1), "50% is not below 50%");
        assert!(kill_lemma_fired(49, 100, 1));
        assert!(!kill_lemma_fired(49, 100, 0), "only after one repair cycle");
        // KILL-MARROW-GUARD: 5·10⁻³ misses the 10⁻³ target and stays; above 10⁻² on either backend fires.
        let mid = GuardRun {
            fallbacks: 5,
            worlds: 1_000,
        };
        let ok = GuardRun {
            fallbacks: 0,
            worlds: 1_000,
        };
        assert!(!guard_rate_meets_target(mid));
        assert!(guard_rate_meets_target(ok));
        assert!(!kill_marrow_guard_fired(&[mid, ok], true));
        assert!(!kill_marrow_guard_fired(
            &[GuardRun {
                fallbacks: 10,
                worlds: 1_000
            }],
            true
        ));
        assert!(kill_marrow_guard_fired(
            &[
                ok,
                GuardRun {
                    fallbacks: 11,
                    worlds: 1_000
                }
            ],
            true
        ));
        assert!(
            kill_marrow_guard_fired(&[ok, ok], false),
            "not bit-identical decides alone"
        );
        // KILL-SKEL-ALIAS: GATE-SKEL-04 wants 36 of 40; fewer than half decided fires.
        assert!(
            !kill_skel_alias_fired(false, 30, 40),
            "30 of 40 fails the gate, not the kill"
        );
        assert!(!kill_skel_alias_fired(false, 20, 40));
        assert!(kill_skel_alias_fired(false, 19, 40));
        assert!(kill_skel_alias_fired(true, 40, 40));
        // KILL-SKEL-SUBST: a saving of exactly 20% stays; 19% fires; a reuse mismatch fires after repair.
        assert!(!kill_skel_subst_fired(false, 0, 1_000, 800));
        assert!(kill_skel_subst_fired(false, 0, 1_000, 810));
        assert!(
            kill_skel_subst_fired(false, 0, 1_000, 1_200),
            "no saving at all"
        );
        assert!(!kill_skel_subst_fired(true, 0, 1_000, 500));
        assert!(kill_skel_subst_fired(true, 1, 1_000, 500));
        // KILL-SINEW-ROWS: 1.5 times the iterations stays, more fires; 20% throughput loss stays, more fires.
        assert!(!kill_sinew_rows_fired(150, 100, 80, 100, 1));
        assert!(kill_sinew_rows_fired(151, 100, 100, 100, 1));
        assert!(kill_sinew_rows_fired(100, 100, 79, 100, 1));
        assert!(
            !kill_sinew_rows_fired(151, 100, 79, 100, 0),
            "only after one repair cycle"
        );
        // The thresholds are the seeded text's.
        let text = |id: &str| SEEDS.iter().find(|s| s.id == id).expect("seed").trigger;
        assert!(
            text(KILL_FSIM).contains("two weeks")
                && text(KILL_FSIM).contains("20% of working days")
        );
        assert!(text("KILL-LEMMA").contains("below 50%"));
        assert!(text("KILL-MARROW-GUARD").contains("above 10⁻²"));
        assert!(text("KILL-SKEL-SUBST").contains("less than 20%"));
        assert!(text("KILL-SKEL-ALIAS").contains("fewer than half"));
        assert!(
            text("KILL-SINEW-ROWS").contains("1.5 times")
                && text("KILL-SINEW-ROWS").contains("more than 20%")
        );
    }

    /// AC5: KILL-SINEW-SEA (and the three Marrow pilot rows) load from their `introduce` amendments; without
    /// the amendment the row is refused `changed-without-amendment`; an amendment dated after a receipt of the
    /// pilot it reads is refused `amended-after-measurement`; with the row registered, a pilot naming it is no
    /// longer blocked as `to-register`.
    #[test]
    fn sea_row_introduced() {
        let reg = committed();
        for s in INTRODUCED {
            let g = reg.get(s.id).expect("row");
            assert_eq!(g.kill.mode, KillMode::PilotBeforeFunding, "{}", s.id);
            let amds: Vec<_> = reg.amendments.iter().filter(|a| a.gate == s.id).collect();
            if s.id == KILL_SINEW_SEA {
                assert_eq!(
                    amds.len(),
                    2,
                    "KILL-SINEW-SEA has introduce (AMD-0001) + reads (AMD-0026)"
                );
                assert_eq!(amds[1].field.as_str(), "reads");
                assert_eq!(amds[1].old, "[]");
                assert_eq!(amds[1].new, "[\"PILOT-SINEW-01\"]");
            } else {
                assert_eq!(amds.len(), 1, "{} has one amendment", s.id);
            }
            assert_eq!(amds[0].field.as_str(), "introduce");
            assert_eq!(amds[0].old, "");
            assert_eq!(
                amds[0].new,
                format_introduce_inline_table(&s.seeded_kill_row()),
                "{}",
                s.id
            );
        }
        let sea = INTRODUCED
            .iter()
            .find(|s| s.id == KILL_SINEW_SEA)
            .expect("SEA");
        assert_eq!((sea.decided, sea.section), ("M6", "15.9"));
        let marrow: Vec<_> = INTRODUCED
            .iter()
            .filter(|s| s.id != KILL_SINEW_SEA)
            .map(|s| (s.id, s.decided, s.reads))
            .collect();
        assert_eq!(
            marrow,
            vec![
                ("KILL-MARROW-WREATH", "M4", &["PILOT-MARROW-02"][..]),
                ("KILL-MARROW-LATTICE", "M1", &["PILOT-C-01"][..]),
                (
                    "KILL-MARROW-INERTIA",
                    "M5",
                    &["PILOT-MARROW-03", "PILOT-C-03"][..]
                ),
            ]
        );
        assert_eq!(
            SEEDS.len(),
            13,
            "the introduced rows leave the seeded count at thirteen"
        );

        // Replay with every other kill row seeded and the introduced rows unseeded: they load from the amendments.
        let unseeded: Vec<&str> = INTRODUCED.iter().map(|s| s.id).collect();
        let mut ctx = ValidationContext::default();
        ctx.kill.seeded_kill_rows = Some(replay_seeds(&reg, &unseeded));
        let text = gates_text();
        assert!(violations_for(&text, &ctx, KILL_SINEW_SEA).is_empty());

        // The same row with no amendment: RC-70.
        let start = text
            .find("[[amendment]]\nid = \"AMD-0001\"")
            .expect("SEA's amendment");
        let end = text[start + 1..]
            .find("\n[[amendment]]\n")
            .map_or(text.len(), |e| start + 1 + e + 1);
        assert!(text[start..end].contains("gate = \"KILL-SINEW-SEA\""));
        let without = format!("{}{}", &text[..start], &text[end..]);
        assert!(
            violations_for(&without, &ctx, KILL_SINEW_SEA)
                .iter()
                .any(|r| r == "changed-without-amendment"),
            "KILL-SINEW-SEA with no amendment must be refused"
        );

        // An amendment dated after a receipt of the pilot KILL-SINEW-SEA reads (PILOT-SINEW-01,
        // bound by AMD-0026 before the first pilot measurement) is refused `amended-after-measurement`;
        // a receipt dated after the amendments loads cleanly.
        let latest_amd_date = reg
            .amendments
            .iter()
            .filter(|a| a.gate == KILL_SINEW_SEA)
            .map(|a| a.date.as_str())
            .max()
            .expect("KILL-SINEW-SEA amendments")
            .to_owned();
        let receipt_before = "2026-11-30T00:00:00Z";
        let receipt_after = "2027-12-01T00:00:00Z";
        assert!(
            receipt_before < latest_amd_date.as_str() && latest_amd_date.as_str() < receipt_after
        );
        let mut ctx_before = ctx.clone();
        ctx_before
            .kill
            .gate_earliest_receipt_ts
            .insert("PILOT-SINEW-01".to_owned(), receipt_before.to_owned());
        assert!(
            violations_for(&text, &ctx_before, KILL_SINEW_SEA)
                .iter()
                .any(|r| r == "amended-after-measurement"),
            "an amendment dated after the pilot's receipt must be refused"
        );
        let mut ctx_after = ctx.clone();
        ctx_after
            .kill
            .gate_earliest_receipt_ts
            .insert("PILOT-SINEW-01".to_owned(), receipt_after.to_owned());
        assert!(violations_for(&text, &ctx_after, KILL_SINEW_SEA).is_empty());

        // Funding: a pilot naming a registered kill gate passes the `to-register` check of N38a-09
        // (pilots::funding blocks only a gate that is neither a gate row nor a kill row of the register).
        let gates = GateRegistry::load(&repo_root()).expect("load the register");
        for s in INTRODUCED {
            assert!(
                gates.is_kill_gate(s.id),
                "{} is a registered kill gate",
                s.id
            );
            assert!(
                gates.get(s.id).is_none(),
                "{} is not a measured gate row",
                s.id
            );
        }
    }

    /// RC-10: KILL-LEMMA's trigger lowered by a dated amendment after the first receipt of GATE-LEMMA-01 is
    /// refused `amended-after-measurement`, naming the row; the same amendment dated before that receipt loads.
    #[test]
    fn trigger_lowered_after_receipt() {
        const ROW: &str = "KILL-LEMMA";
        const LOWERED: &str = "GATE-LEMMA-01 below 40% after one repair cycle";
        let seed = SEEDS.iter().find(|s| s.id == ROW).expect("seed");
        assert_eq!(seed.reads, ["GATE-LEMMA-01"]);
        let text = gates_text();
        let live = format!("trigger = \"{}\"", seed.trigger);
        assert_eq!(
            text.matches(&live).count(),
            1,
            "{ROW}'s seeded trigger appears once"
        );
        let planted = |date: &str| {
            format!(
                "{}\n[[amendment]]\nid = \"AMD-9023\"\ngate = \"{ROW}\"\nfield = \"trigger\"\nold = \"{}\"\nnew = \"{LOWERED}\"\nreason = \"coverage threshold lowered\"\ndate = \"{date}\"\ncommit = \"2323232323232323232323232323232323232323\"\n",
                text.replacen(&live, &format!("trigger = \"{LOWERED}\""), 1),
                seed.trigger,
            )
        };
        let reg = committed();
        let mut ctx = ValidationContext::default();
        ctx.kill.seeded_kill_rows = Some(replay_seeds(&reg, &[]));
        ctx.kill.gate_earliest_receipt_ts.insert(
            "GATE-LEMMA-01".to_owned(),
            "2028-03-01T12:00:00Z".to_owned(),
        );
        let late = violations_for(&planted("2028-03-01T13:00:00Z"), &ctx, ROW);
        assert!(
            late.iter().any(|r| r == "amended-after-measurement"),
            "a trigger lowered after the receipt must be refused naming {ROW}: {late:?}"
        );
        let early = violations_for(&planted("2028-03-01T11:00:00Z"), &ctx, ROW);
        assert!(
            early.is_empty(),
            "the same amendment before the receipt loads: {early:?}"
        );
    }
}
